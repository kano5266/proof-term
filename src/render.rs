//! The render thread. It alone holds the MuPDF document, since mupdf-rs keeps its context per thread. It draws pages
//! and tiles into transmit commands, reads the outline and links, and searches a few pages at a time.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender},
    time::Instant,
};

use mupdf::{Colorspace, DestinationKind, Device, Document, IRect, ImageFormat, Matrix, Outline, Page, Pixmap};
use sha2::{Digest, Sha256};

use crate::{geom::{Px, Rect}, Msg};

/// A whole page (row and column 0) or one tile of it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Part {
    pub page: usize,
    pub row: u32,
    pub col: u32,
}

/// An outline row; `to` is a page (0-based) and a height from its top, in points.
#[derive(Clone, Debug)]
pub struct Entry {
    pub level: usize,
    pub title: String,
    pub to: Option<(usize, Option<f32>)>,
}

/// A page (0-based) and a height from its top, in points; or a web address.
#[derive(Clone, Debug)]
pub enum LinkTo {
    Page(usize, Option<f32>),
    Web(String),
}

/// A link on a page (0-based).
#[derive(Clone, Debug)]
pub struct PageLink {
    pub page: usize,
    pub rect: Rect,
    pub to: LinkTo,
}

/// A search match on a page (0-based).
#[derive(Clone, Copy, Debug)]
pub struct Match {
    pub page: usize,
    pub rect: Rect,
}

/// Pages a search reads before it looks for other work.
const SEARCH_PAGES: usize = 8;

pub enum Req {
    Open { build_no: u32 },
    /// Any case, as MuPDF searches; empty words end a search.
    Search { words: String, search_no: u32 },
    Links { pages: Vec<usize>, build_no: u32 },
    /// `tile`: the tile's rectangle in the page's pixels at `scale`; None for the whole page.
    Page { part: Part, id: u32, tile: Option<Px>, scale: f32, width: u32, dark: bool, direct: bool, known: Option<[u8; 32]>, build_no: u32, urgent: bool },
}

pub enum Resp {
    Opened { build_no: u32, sizes: Vec<(f32, f32)>, outline: Vec<Entry> },
    Found { search_no: u32, matches: Vec<Match>, done: bool },
    Links { build_no: u32, links: Vec<PageLink> },
    OpenFailed { build_no: u32, err: String },
    Page(Prepared),
    PageFailed { part: Part, build_no: u32 },
}

pub struct Prepared {
    pub part: Part,
    pub tiled: bool,
    pub dark: bool,
    pub build_no: u32,
    pub width: u32,
    pub w: u32,
    pub h: u32,
    pub hash: [u8; 32],
    pub cmd: Option<Vec<u8>>, // None: the terminal holds these pixels already
    pub note: String,
    pub temp: Option<PathBuf>, // removed if the command is never sent
}

/// How pages leave the reader: wrapped for tmux, and in 16 levels a channel (the setting `pages = color16`).
#[derive(Clone, Copy)]
pub struct Output {
    pub tmux: bool,
    pub color16: bool,
}

pub fn spawn(path: PathBuf, out: Sender<Msg>, o: Output) -> Sender<Req> {
    let (tx, rx) = std::sync::mpsc::channel::<Req>();
    std::thread::spawn(move || run(path, rx, out, o));
    tx
}

fn run(path: PathBuf, rx: Receiver<Req>, out: Sender<Msg>, o: Output) {
    let mut doc: Option<(Document, u32)> = None;
    let mut queue: VecDeque<Req> = VecDeque::new();
    let mut search: Option<(String, u32, usize)> = None; // the words, their number, the next page to read
    loop {
        while let Ok(r) = rx.try_recv() {
            queue.push_back(r);
        }
        if let Some(i) = queue.iter().rposition(|r| matches!(r, Req::Search { .. })) {
            if let Some(Req::Search { words, search_no }) = queue.remove(i) {
                search = Some((words, search_no, 0));
            }
            queue.retain(|r| !matches!(r, Req::Search { .. }));
        }
        if queue.is_empty() {
            if let (Some((words, search_no, next)), Some((d, _))) = (&mut search, &doc) {
                let n = d.page_count().unwrap_or(0).max(0) as usize;
                let end = (*next + SEARCH_PAGES).min(n);
                let matches = if words.is_empty() { vec![] } else { (*next..end).flat_map(|p| find(d, p, words)).collect() };
                let done = words.is_empty() || end >= n;
                let resp = Resp::Found { search_no: *search_no, matches, done };
                if done { search = None } else { *next = end }
                if out.send(Msg::Render(resp)).is_err() {
                    return;
                }
                continue;
            }
            match rx.recv() {
                Ok(r) => queue.push_back(r),
                Err(_) => return,
            }
            continue;
        }
        let i = queue
            .iter()
            .position(|r| matches!(r, Req::Open { .. }))
            .or_else(|| queue.iter().position(|r| matches!(r, Req::Page { urgent: true, .. })))
            .unwrap_or(0);
        let req = queue.remove(i).unwrap();
        let resp = match req {
            Req::Open { build_no } => match open(&path) {
                Ok((d, sizes)) => {
                    let outline = d.outlines().map(|o| { let mut v = vec![]; flatten(&o, 0, &mut v); v }).unwrap_or_default();
                    doc = Some((d, build_no));
                    Resp::Opened { build_no, sizes, outline }
                }
                Err(err) => Resp::OpenFailed { build_no, err },
            },
            Req::Search { .. } => continue,
            Req::Links { pages, build_no } => {
                let Some((d, _)) = &doc else { continue };
                Resp::Links { build_no, links: pages.into_iter().flat_map(|p| links(d, p)).collect() }
            }
            Req::Page { part, id, tile, scale, width, dark, direct, known, build_no, .. } => {
                // a request of another build is answered, so that nothing waits for it
                let Some((d, _)) = doc.as_ref().filter(|(_, g)| *g == build_no) else {
                    if out.send(Msg::Render(Resp::PageFailed { part, build_no })).is_err() { return; }
                    continue;
                };
                match prepare(d, part, id, tile, scale, width, dark, direct, known, build_no, o) {
                    Some(p) => Resp::Page(p),
                    None => Resp::PageFailed { part, build_no },
                }
            }
        };
        if out.send(Msg::Render(resp)).is_err() {
            return;
        }
    }
}

/// The outline as rows, depth first. MuPDF gives each point in the page's own coordinates, from the top.
fn flatten(list: &[Outline], level: usize, out: &mut Vec<Entry>) {
    for o in list {
        let to = o.dest.map(|d| (d.loc.page_number as usize, dest_y(d.kind)));
        out.push(Entry { level, title: o.title.trim().to_string(), to });
        flatten(&o.down, level + 1, out);
    }
}

fn dest_y(kind: DestinationKind) -> Option<f32> {
    match kind {
        DestinationKind::XYZ { top, .. } | DestinationKind::FitH { top } | DestinationKind::FitBH { top } => top,
        DestinationKind::FitR { bottom, .. } => Some(bottom), // mupdf-rs (destination.rs) puts MuPDF's y in `bottom`; with y running down it is the top edge
        _ => None,
    }
}

fn links(d: &Document, page: usize) -> Vec<PageLink> {
    let Ok(p) = d.load_page(page as i32) else { return vec![] };
    let Ok(b) = p.bounds() else { return vec![] };
    let Ok(all) = p.links() else { return vec![] };
    all.filter_map(|l| {
        let to = match l.dest {
            Some(dest) => LinkTo::Page(dest.loc.page_number as usize, dest_y(dest.kind)),
            None if l.uri.contains(':') && !l.uri.starts_with('#') => LinkTo::Web(l.uri.clone()),
            None => return None,
        };
        let r = l.bounds;
        Some(PageLink { page, rect: points(r.x0 - b.x0, r.y0 - b.y0, r.x1 - r.x0, r.y1 - r.y0), to })
    })
    .collect()
}

/// MuPDF's single-precision box in points as a Rect.
fn points(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x: x as f64, y: y as f64, w: w as f64, h: h as f64 } }

fn find(d: &Document, page: usize, words: &str) -> Vec<Match> {
    let Ok(p) = d.load_page(page as i32) else { return vec![] };
    let Ok(b) = p.bounds() else { return vec![] };
    let Ok(quads) = p.search(words, 1000) else { return vec![] };
    quads
        .iter()
        .map(|q| {
            let xs = [q.ul.x, q.ur.x, q.ll.x, q.lr.x];
            let ys = [q.ul.y, q.ur.y, q.ll.y, q.lr.y];
            let (x0, x1) = (xs.iter().cloned().fold(f32::MAX, f32::min), xs.iter().cloned().fold(f32::MIN, f32::max));
            let (y0, y1) = (ys.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(f32::MIN, f32::max));
            Match { page, rect: points(x0 - b.x0, y0 - b.y0, x1 - x0, y1 - y0) }
        })
        .collect()
}

/// Proof's Dark Page: inverted, then turned half round the grey axis, so hues are kept.
pub fn darken(c: [u8; 3]) -> [u8; 3] {
    let m2 = (c[0] as i32 + c[1] as i32 + c[2] as i32) * 2 / 3;
    c.map(|v| (255 + v as i32 - m2).clamp(0, 255) as u8)
}

fn open(path: &Path) -> Result<(Document, Vec<(f32, f32)>), String> {
    let d = Document::open(path.to_str().ok_or("path not UTF-8")?).map_err(|e| e.to_string())?;
    let n = d.page_count().map_err(|e| e.to_string())?;
    if n <= 0 {
        return Err("no pages".into());
    }
    let mut sizes = Vec::with_capacity(n as usize);
    for i in 0..n {
        let b = d.load_page(i).and_then(|p| p.bounds()).map_err(|e| e.to_string())?;
        sizes.push((b.x1 - b.x0, b.y1 - b.y0));
    }
    Ok((d, sizes))
}

/// A page or one tile of it drawn at `m`, its contents only, as to_pixmap without extras.
fn draw(p: &Page, m: &Matrix, cs: &Colorspace, tile: Option<Px>, scale: f32) -> Option<Pixmap> {
    let Some(t) = tile else { return p.to_pixmap(m, cs, false, false).ok() };
    let b = p.bounds().ok()?;
    let (bx, by) = ((b.x0 * scale).floor() as i32, (b.y0 * scale).floor() as i32);
    let mut pix = Pixmap::new_with_rect(cs, IRect { x0: bx + t.x0 as i32, y0: by + t.y0 as i32, x1: bx + t.x1 as i32, y1: by + t.y1 as i32 }, false).ok()?;
    pix.clear_with(255).ok()?;
    let dev = Device::from_pixmap(&pix).ok()?;
    p.run_contents(&dev, m).ok()?;
    drop(dev); // MuPDF finishes the drawing when the device closes
    Some(pix)
}

#[allow(clippy::too_many_arguments)]
fn prepare(d: &Document, part: Part, id: u32, tile: Option<Px>, scale: f32, width: u32, dark: bool, direct: bool, known: Option<[u8; 32]>, build_no: u32, o: Output) -> Option<Prepared> {
    let t0 = Instant::now();
    let page = part.page;
    let p = d.load_page(page as i32).ok()?;
    let m = Matrix::new_scale(scale, scale);
    let pix = draw(&p, &m, &Colorspace::device_rgb(), tile, scale)?;
    let (w, h, stride) = (pix.width(), pix.height(), pix.stride() as usize);
    let samples = pix.samples();
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h as usize {
        rgb.extend_from_slice(&samples[y * stride..y * stride + w as usize * 3]);
    }
    if dark {
        for c in rgb.chunks_exact_mut(3) {
            let d = darken([c[0], c[1], c[2]]);
            c.copy_from_slice(&d);
        }
    }
    if o.color16 {
        for v in rgb.iter_mut() {
            *v = *v / 17 * 17;
        }
    }
    let t_render = t0.elapsed().as_secs_f64() * 1000.0;
    let hash: [u8; 32] = Sha256::digest(&rgb).into();
    let tiled = tile.is_some();
    let name = if tiled { format!("p{} tile {},{}", page + 1, part.row, part.col) } else { format!("p{}", page + 1) };
    if known == Some(hash) {
        let note = format!("{name} unchanged (render {:.0} ms)", t_render);
        return Some(Prepared { part, tiled, dark, build_no, width, w, h, hash, cmd: None, note, temp: None });
    }
    let t1 = Instant::now();
    let mut temp = None;
    let (cmd, note) = if direct {
        let grey = rgb.chunks_exact(3).all(|c| c[0] == c[1] && c[1] == c[2]);
        let mut png = Vec::new();
        if grey {
            // one channel of the pixels already drawn (and darkened): R = G = B
            let mut g = Pixmap::new_with_w_h(&Colorspace::device_gray(), w as i32, h as i32, false).ok()?;
            let stride = g.stride() as usize;
            let dst = g.samples_mut();
            for (i, c) in rgb.chunks_exact(3).enumerate() {
                dst[(i / w as usize) * stride + i % w as usize] = c[0];
            }
            g.write_to(&mut png, ImageFormat::PNG).ok()?;
        } else if dark || o.color16 {
            let mut px = Pixmap::new_with_w_h(&Colorspace::device_rgb(), w as i32, h as i32, false).ok()?;
            let stride = px.stride() as usize;
            let dst = px.samples_mut();
            for y in 0..h as usize {
                dst[y * stride..y * stride + w as usize * 3].copy_from_slice(&rgb[y * w as usize * 3..(y + 1) * w as usize * 3]);
            }
            px.write_to(&mut png, ImageFormat::PNG).ok()?;
        } else {
            pix.write_to(&mut png, ImageFormat::PNG).ok()?;
        }
        let kb = png.len() * 4 / 3 / 1024;
        (crate::kitty::transmit_png(o.tmux, id, &png), format!("{name} {}x{} render {:.0} ms, png {:.0} ms, {} {} KB", w, h, t_render, t1.elapsed().as_secs_f64() * 1000.0, if grey { "grey" } else { "colour" }, kb))
    } else {
        let path = std::env::temp_dir().join(format!("tty-graphics-protocol-proof-term-rs-{}-{}-{}-{}-{}.rgb", std::process::id(), page + 1, part.row, part.col, t0.elapsed().as_nanos()));
        std::fs::write(&path, &rgb).ok()?;
        let cmd = crate::kitty::transmit_file(o.tmux, id, w, h, &path);
        temp = Some(path);
        (cmd, format!("{name} {}x{} render {:.0} ms, write {:.0} ms", w, h, t_render, t1.elapsed().as_secs_f64() * 1000.0))
    };
    Some(Prepared { part, tiled, dark, build_no, width, w, h, hash, cmd: Some(cmd.into_bytes()), note, temp })
}
