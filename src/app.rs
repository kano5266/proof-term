//! The reader: one PDF as a column of pages, its place, zoom and motion, the images the terminal holds, SyncTeX both
//! ways, and the loop that reads keys, clicks, file changes and sync requests. It follows Proof's reader
//! (Sources/Proof/Reader.swift).

mod hints;
mod images;
mod outline;
mod places;
mod search;
mod view;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, RecvTimeoutError, Sender},
    time::{Duration, Instant, SystemTime},
};

use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};

use crate::{
    config::{sgr, Colour, Config, Look, Settings},
    geom::Rect,
    kitty::{self, MARK_Z, MATCH_Z, PAGE_Z},
    link, log,
    render::{darken, Entry, Part, Prepared, Req, Resp},
    synctex, Msg,
};
use hints::Hints;
use images::{Held, Ids, Images};
use outline::Outline;
use places::{keep_marks, keep_place, recall, recall_marks};
use search::Search;
pub use view::Size;
use view::{clamp_zoom, next_level, InView, Place, View};

const KEEP_AROUND: usize = 3;
const MARK_TIME: Duration = Duration::from_millis(1600); // Proof's (Sources/Proof/Reader.swift)
const SAY_TIME: Duration = Duration::from_secs(4);
const NO_SYNCTEX: &str = "No SyncTeX data: build with -synctex=1";
const JUMPS: usize = 100; // Proof's (Sources/Proof/Reader.swift)
const MATCHES_SHOWN: usize = 500;

/// A SyncTeX mark; its rect is in the page's points.
struct Mark { id: u32, page: usize, rect: Rect, until: Instant, sent: bool }

/// A sync request waiting for a build: its line and file, the tries so far, when to try again.
struct WaitingSync { line: usize, tex: String, tries: u32, at: Instant }

#[derive(PartialEq, Clone, Copy)]
enum Focus { Page, Prompt, Outline, Hints }

#[derive(PartialEq, Clone, Copy, Debug)]
pub enum K { Char(char), Ctrl(char), Up, Down, Left, Right, PageUp, PageDown, Enter, Esc, Wheel(i64), WheelX(i64), Other }

/// A build still opening when the reader stopped waiting: its number, the file's stamp, when it was asked for.
struct Opening { build_no: u32, stamp: Option<(SystemTime, u64)>, asked: Instant }

pub struct App {
    path: PathBuf,
    sizes: Vec<(f32, f32)>,
    view: View,
    dark: bool,
    look: Look,
    settings: Settings,
    night: bool, // the terminal's dark theme
    direct: bool,
    tmux: bool,
    build_no: u32,
    stamp: Option<(SystemTime, u64)>,
    req: Sender<Req>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    stash: VecDeque<Msg>,
    ids: Ids,
    img: Images,
    match_ids: (u32, u32), // the images every search match is a crop of: the others, the one gone to
    focus: Focus,
    typed: String,
    count: Option<usize>, // a count typed before a key (12G)
    pending_g: bool,
    pending_key: Option<char>, // m, ' or `, Z, [ or ], waiting for the key after it
    named: HashMap<char, Place>, // vim's marks, kept per file
    back: Vec<Place>,
    forward: Vec<Place>,
    search: Search,
    outline: Outline,
    hints: Hints,
    reload_at: Option<Instant>,
    opening: Option<Opening>,
    resend_at: Option<Instant>,
    said: Option<(String, Instant)>,
    history: Vec<String>,    // the / line's history
    recalled: Option<usize>, // where Up and Down are in it
    marks: Vec<Mark>,
    waiting_sync: Option<WaitingSync>,
    editor_pane: Option<String>,
    quit: bool,
    script: VecDeque<(Instant, char)>,
}

fn write_out(b: &[u8]) {
    let mut o = std::io::stdout().lock();
    let _ = o.write_all(b);
    let _ = o.flush();
}

pub fn stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// An image of one colour, `w` by `h` pixels.
fn fill(tmux: bool, id: u32, w: i64, h: i64, rgba: [u8; 4]) -> String {
    let data: Vec<u8> = rgba.iter().copied().cycle().take(w as usize * h as usize * 4).collect();
    kitty::transmit_rgba_z(tmux, id, w as u32, h as u32, &data)
}

/// The terminal cells a character takes: two for wide ones (CJK, Hangul, full-width forms, most emoji).
fn cells(c: char) -> usize {
    let u = c as u32;
    let wide = matches!(u, 0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1FAFF | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

/// `s` cut to `width` cells with an ellipsis, or padded to it with spaces.
fn fit(s: &str, width: usize) -> String {
    let total: usize = s.chars().map(cells).sum();
    let mut out = String::new();
    let mut used = 0;
    let room = if total > width { width.saturating_sub(1) } else { width };
    for c in s.chars() {
        if used + cells(c) > room { break; }
        out.push(c);
        used += cells(c);
    }
    if total > width && width > 0 { out.push('…'); used += 1; }
    out.extend(std::iter::repeat_n(' ', width.saturating_sub(used)));
    out
}

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(path: PathBuf, sizes: Vec<(f32, f32)>, outline: Vec<Entry>, size: Size, cfg: Config, night: bool, direct: bool, tmux: bool, req: Sender<Req>, tx: Sender<Msg>, rx: Receiver<Msg>) -> Self {
        let view = View::new(size, &sizes, cfg.settings.page_gap);
        let (look, settings) = (cfg.look, cfg.settings);
        let now = Instant::now();
        let mut app = App {
            stamp: stamp(&path), path, sizes, view, dark: settings.dark_pages, look, settings, night,
            direct, tmux, build_no: 0,
            req, tx, rx, stash: VecDeque::new(), ids: Ids::new(), img: Images::default(), match_ids: (0, 0),
            focus: Focus::Page, typed: String::new(), count: None, pending_g: false, pending_key: None, named: HashMap::new(), back: vec![], forward: vec![],
            search: Search::default(), outline: Outline { entries: outline, ..Default::default() }, hints: Hints::default(),
            reload_at: None, opening: None, resend_at: None, said: None, history: vec![], recalled: None,
            marks: vec![], waiting_sync: None, editor_pane: None, quit: false, script: VecDeque::new(),
        };
        app.match_ids = (app.ids.take(), app.ids.take());
        app.named = recall_marks(&app.path);
        let left = recall(&app.path);
        if let Some((_, z)) = left { app.view.zoom = clamp_zoom(z); }
        app.relayout();
        if let Some((at, _)) = left {
            app.put(at, app.view.view_w() / 2, 0);
            log(&format!("opened where it was left: page {}, zoom {:.2}", at.page + 1, app.view.zoom));
        }
        // for trials: PROOF_TERM_KEYS typed one key every PROOF_TERM_STEP seconds
        if let Ok(keys) = std::env::var("PROOF_TERM_KEYS") {
            let step: f64 = std::env::var("PROOF_TERM_STEP").ok().and_then(|s| s.parse().ok()).unwrap_or(0.8);
            for (i, c) in keys.chars().enumerate().filter(|(_, c)| *c != ' ') {
                app.script.push_back((now + Duration::from_secs_f64(step * (i + 1) as f64), c));
            }
        }
        app
    }

    // ---------- the view ----------

    fn relayout(&mut self) {
        if self.view.relayout(&self.sizes, self.settings.page_gap) {
            self.free_pages();
        }
    }

    /// Moves the view at once so that a place comes under a point of it.
    fn put(&mut self, at: Place, vx: i64, vy: i64) {
        self.stop();
        self.view.put(at, vx, vy);
    }

    /// Proof's reveal (Sources/Proof/Reader.swift): a box, in page points, put a third of the way down.
    fn reveal(&mut self, p: usize, r: Rect, hidden_only: bool) {
        let b = self.view.column_px(p, r);
        let v = self.view.view_rect();
        let across = b.x0 >= v.x0 && b.x1 <= v.x1;
        if hidden_only && b.y0 >= v.y0 && b.y1 <= v.y1 && across { return; }
        self.mark_jump();
        self.stop();
        self.view.reveal(p, b, across);
    }

    /// The frame drawn and the pages around it asked for.
    fn show(&mut self) {
        self.draw();
        self.prefetch();
    }

    fn say(&mut self, s: impl Into<String>) {
        let s = s.into();
        log(&format!("say: {s}"));
        self.said = Some((s, Instant::now() + SAY_TIME));
        self.draw();
    }

    pub fn start(&mut self) {
        write_out(kitty::anchor(self.tmux, self.view.anchor_col(), self.ids.anchor).as_bytes());
        self.show();
        // tmux redraws the pane after the alternate screen is entered, and that clear deletes the images sent before
        if self.tmux {
            self.resend_at = Some(Instant::now() + Duration::from_millis(300));
        }
    }

    fn resend(&mut self) {
        let mut out = String::from("\x1b[2J");
        out += &kitty::anchor(self.tmux, self.view.anchor_col(), self.ids.anchor);
        write_out(out.as_bytes());
        self.img.lost();
        for m in &mut self.marks {
            m.sent = false;
        }
        self.search.sent = false;
        self.search.placed = false;
        self.outline.drawn = None;
        self.show();
        log("resend: everything sent again");
    }

    /// Lays the page area out again at the same place, after its size changed.
    fn reframe(&mut self) {
        let kept = self.view.place();
        self.relayout();
        self.put(kept, self.view.view_w() / 2, 0);
        self.free_pages();
        self.drop_marks();
        self.drop_match_images();
        write_out(std::mem::take(&mut self.img.queued).as_bytes());
        self.resend();
    }

    fn resize(&mut self) {
        let Some(s) = Size::now() else { return };
        if s == self.view.size || s.cell_w() == 0 || s.cell_h() == 0 { return; }
        self.view.size = s;
        self.reframe();
    }

    fn free_pages(&mut self) { self.img.free_all(&mut self.ids, self.tmux); }

    fn free_mark(&mut self, m: &Mark) {
        self.img.queued += &kitty::free(self.tmux, m.id);
        self.ids.give_back(m.id);
    }

    fn drop_marks(&mut self) {
        for m in std::mem::take(&mut self.marks) {
            self.free_mark(&m);
        }
    }

    fn drop_match_images(&mut self) {
        if self.search.sent {
            self.img.queued += &kitty::free(self.tmux, self.match_ids.0);
            self.img.queued += &kitty::free(self.tmux, self.match_ids.1);
        }
        self.search.sent = false;
        self.search.placed = false;
    }

    /// A colour darkened when the pages are.
    fn tone(&self, c: [u8; 4]) -> [u8; 4] {
        if !self.dark { return c; }
        let [r, g, b] = darken([c[0], c[1], c[2]]);
        [r, g, b, c[3]]
    }

    // ---------- a new build ----------

    fn reload(&mut self) {
        let st = stamp(&self.path);
        if st.is_some() && st == self.stamp { return; }
        if self.opening.is_some() { return; }
        let t0 = Instant::now();
        let build_no = self.build_no + 1;
        let _ = self.req.send(Req::Open { build_no });
        match self.wait(|r| matches!(r, Resp::Opened { build_no: g, .. } | Resp::OpenFailed { build_no: g, .. } if *g == build_no)) {
            Some(Resp::Opened { sizes, outline, .. }) => self.opened(build_no, st, sizes, outline, t0),
            Some(_) => log("reload: not readable yet (written halfway?); waiting for the next write"),
            None => {
                self.opening = Some(Opening { build_no, stamp: st, asked: t0 });
                log("reload: still opening after 5 s; shown once open");
            }
        }
    }

    /// A new build opened: laid out at the same place, its search found again.
    fn opened(&mut self, build_no: u32, st: Option<(SystemTime, u64)>, sizes: Vec<(f32, f32)>, outline: Vec<Entry>, t0: Instant) {
        self.stamp = st;
        let kept = self.view.place();
        let kept_offset = self.view.offset;
        self.stop();
        self.build_no = build_no;
        self.sizes = sizes;
        self.outline.entries = outline;
        self.outline.folded.retain(|&i| i < self.outline.entries.len());
        self.outline.chosen = self.outline.chosen.min(self.outline.entries.len().saturating_sub(1));
        self.img.pending.clear();
        self.relayout();
        self.put(kept, self.view.view_w() / 2, 0);
        let gone: Vec<Part> = self.img.of.keys().copied().filter(|p| p.page >= self.sizes.len()).collect();
        for p in gone {
            self.img.free(&mut self.ids, self.tmux, p);
        }
        self.drop_marks();
        if !self.search.words.is_empty() {
            let words = self.search.words.clone();
            self.find(words, false);
        }
        log(&format!("reload: build {}, {} pages, opened in {:.1} ms; offset {} → {}", build_no, self.sizes.len(), t0.elapsed().as_secs_f64() * 1000.0, kept_offset, self.view.offset));
        if self.view.outline_open && self.outline.entries.is_empty() {
            self.view.outline_open = false;
            if self.focus == Focus::Outline { self.focus = Focus::Page; }
            return self.reframe();
        }
        self.show();
    }

    // ---------- SyncTeX ----------

    /// Forward search; while a build runs, tried again every 250 ms, 40 times at most (Sources/Proof/Reader.swift).
    fn sync(&mut self, line: usize, tex: String, tries: u32) {
        let busy = synctex::busy(&self.path);
        if !busy {
            self.reload();
        }
        if busy || stamp(&self.path) != self.stamp {
            if tries < 40 {
                self.waiting_sync = Some(WaitingSync { line, tex, tries: tries + 1, at: Instant::now() + Duration::from_millis(250) });
            }
            return;
        }
        self.waiting_sync = None;
        if !synctex::has_data(&self.path) {
            return self.say(NO_SYNCTEX);
        }
        let boxes = synctex::forward(&self.path, &tex, line);
        let sizes = self.sizes.clone();
        let Some((page, rects)) = synctex::pick(&boxes, |p| sizes.get(p.wrapping_sub(1)).map(|s| (s.0 as f64, s.1 as f64))) else {
            return self.say(format!("Line {line} is not in this PDF"));
        };
        let p = page - 1;
        if p >= self.sizes.len() {
            return self.say(format!("Line {line} is not in this PDF"));
        }
        self.reveal(p, rects[0], true);
        let until = Instant::now() + MARK_TIME;
        for r in rects.into_iter().filter(|r| r.h > 0.0) {
            // Proof's margins (Sources/Proof/Reader.swift)
            let rect = Rect { x: r.x - 3.0, y: r.y - 1.0, w: r.w + 6.0, h: r.h + 2.0 };
            let id = self.ids.take();
            self.marks.push(Mark { id, page: p, rect, until, sent: false });
        }
        log(&format!("sync: line {line} → page {page}, offset {}, {}", self.view.offset, self.view.offset_x));
        self.show();
    }

    /// On the outline, goes to the row; on a page, inverse search from the cell's middle.
    fn click(&mut self, col: u16, row: u16) {
        if row as i64 >= self.view.size.rows as i64 - 1 { return; }
        if self.view.outline_open && (col as i64) < self.view.outline_w() - 1 {
            let rows = self.outline_rows();
            if let Some(&i) = rows.get(self.outline.top + row as usize) {
                self.outline.chosen = i;
                self.go_section(i);
            }
            return;
        }
        if self.focus == Focus::Outline { self.focus = Focus::Page; }
        let Some((p, x_pt, y_pt)) = self.view.point_at(col, row) else { return };
        if !synctex::has_data(&self.path) {
            return self.say(NO_SYNCTEX);
        }
        let Some((file, line)) = synctex::backward(&self.path, p + 1, x_pt, y_pt) else {
            log(&format!("click: page {} ({x_pt:.0}, {y_pt:.0}) has no source line", p + 1));
            return;
        };
        if !file.exists() {
            let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            return self.say(format!("Not found: {name}"));
        }
        log(&format!("click: page {} ({x_pt:.0}, {y_pt:.0}) → {}:{line}", p + 1, file.display()));
        link::show_in_editor(file, line, self.editor_pane.clone(), self.tx.clone());
    }

    // ---------- zoom ----------

    fn set_zoom(&mut self, z: f64, keep: Place, vx: i64, vy: i64) {
        let z = clamp_zoom(z);
        if (z - self.view.zoom).abs() > 1e-9 {
            self.view.zoom = z;
            self.free_pages();
            self.drop_marks();
            self.relayout();
            log(&format!("zoom {:.0}%, pages {} px wide{}", z * 100.0, self.view.wide(), if self.view.tile.is_some() { ", in tiles" } else { "" }));
        }
        self.put(keep, vx, vy);
        self.show();
    }

    /// A zoom about the view's middle.
    fn zoom_middle(&mut self, z: f64) {
        let (vx, vy) = (self.view.view_w() / 2, self.view.view_h() / 2);
        self.set_zoom(z, self.view.place_at(vx, vy), vx, vy);
    }

    fn zoom_step(&mut self, bigger: bool) { self.zoom_middle(next_level(self.view.zoom, bigger)); }

    fn fit_width(&mut self) {
        if self.view.zoom == 1.0 { return; }
        self.zoom_middle(1.0);
    }

    fn whole_page(&mut self) {
        let (vw, vh) = (self.view.view_w(), self.view.view_h());
        let p = self.view.place_at(vw / 2, vh / 2).page;
        let fitted = self.view.layout.heights[p] as f64 / self.view.zoom;
        let z = ((vh - 2) as f64 / fitted).min(1.0);
        self.set_zoom(z, Place { page: p, fx: 0.5, fy: 0.0 }, vw / 2, 0);
    }

    fn toggle_dark(&mut self) {
        self.dark = !self.dark;
        self.free_pages();
        self.recolour_marks();
        log(&format!("dark {}", self.dark));
        self.show();
    }

    /// The marks' and matches' images sent again in the new colours.
    fn recolour_marks(&mut self) {
        for m in &mut self.marks {
            self.img.queued += &kitty::free(self.tmux, m.id);
            m.sent = false;
        }
        self.drop_match_images();
    }

    fn set_night(&mut self, night: bool) {
        if night == self.night { return; }
        self.night = night;
        self.recolour_marks();
        self.outline.drawn = None;
        log(&format!("night {night}"));
        self.draw();
    }

    // ---------- the jump list ----------

    fn mark_jump(&mut self) {
        let here = self.view.place();
        if self.back.last().is_some_and(|&last| self.view.same_place(last, here)) { return; }
        self.back.push(here);
        if self.back.len() > JUMPS { self.back.remove(0); }
        self.forward.clear();
    }

    /// Back or forward in the jump list.
    fn jump(&mut self, back: bool) {
        let here = self.view.place();
        let Some(to) = (if back { self.back.pop() } else { self.forward.pop() }) else { return };
        if back { self.forward.push(here) } else { self.back.push(here) }
        self.put(to, self.view.view_w() / 2, 0);
        self.show();
    }

    /// m and a letter: a mark here, kept with the file.
    fn set_mark(&mut self, c: char) {
        self.named.insert(c, self.view.place());
        keep_marks(&self.path, &self.named);
        log(&format!("mark {c} set on page {}", self.view.place().page + 1));
    }

    /// ' or ` and a letter: back to the mark, a jump.
    fn go_mark(&mut self, c: char) {
        let Some(&at) = self.named.get(&c) else { return self.say(format!("Mark {c} not set")) };
        self.mark_jump();
        self.put(at, self.view.view_w() / 2, 0);
        log(&format!("mark {c} → page {}", self.view.here() + 1));
        self.show();
    }

    /// '' as vim's: to where the last jump left, and again back.
    fn swap_jump(&mut self) {
        let here = self.view.place();
        let Some(to) = self.back.pop() else { return };
        self.back.push(here);
        self.put(to, self.view.view_w() / 2, 0);
        log(&format!("'' → page {}", self.view.here() + 1));
        self.show();
    }

    // ---------- motion ----------

    fn cut_by(&mut self, dx: i64, dy: i64) {
        self.stop();
        self.view.cut_by(dx, dy);
        self.show();
    }

    fn jump_to(&mut self, y: i64) {
        self.mark_jump();
        self.cut_by(0, self.view.clamped(y) - self.view.offset);
    }

    fn glide(&mut self, rows: i64) {
        if self.view.glide(rows) { self.prefetch(); }
    }

    fn wheel(&mut self, dx: i64, dy: i64) {
        if self.view.wheel(dx, dy, self.settings.wheel_rows) { self.prefetch(); }
    }

    fn stop(&mut self) {
        if let Some(s) = self.view.stop() {
            log(&format!("{} ended: {} frames in {:.0} ms, worst frame {:.1} ms, pages left out {}", s.kind, s.frames, s.start.elapsed().as_secs_f64() * 1000.0, s.worst, s.skipped));
        }
    }

    fn tick(&mut self) {
        if !self.view.moving() { return self.stop(); }
        self.view.step(Instant::now());
        let t0 = Instant::now();
        self.draw();
        self.view.stats.frames += 1;
        self.view.stats.worst = self.view.stats.worst.max(t0.elapsed().as_secs_f64() * 1000.0);
        if !self.view.moving() { self.stop(); self.prefetch(); }
    }

    // ---------- pages ----------

    /// The image held for a part if it is of this layout, from any build.
    fn of_layout(&self, part: Part) -> Option<&Held> {
        self.img.held.get(&part).filter(|s| s.width == self.view.layout.width && s.tiled == self.view.tile.is_some())
    }

    fn held(&self, part: Part) -> Option<&Held> { self.of_layout(part).filter(|s| s.build_no == self.build_no) }

    fn known(&self, part: Part) -> Option<[u8; 32]> { self.of_layout(part).map(|s| s.hash) }

    fn ask(&mut self, part: Part, urgent: bool) {
        let (scale, width) = (self.view.layout.scales[part.page], self.view.layout.width);
        let id = self.img.id(&mut self.ids, part);
        let _ = self.req.send(Req::Page { part, id, tile: self.view.tile_of(part), scale, width, dark: self.dark, direct: self.direct, known: self.known(part), build_no: self.build_no, urgent });
    }

    fn fits(&self, p: &Prepared) -> bool {
        p.build_no == self.build_no && p.width == self.view.layout.width && p.tiled == self.view.tile.is_some() && p.dark == self.dark
    }

    fn take(&mut self, p: Prepared, out: &mut Vec<u8>) -> (u32, u32) {
        if let Some(cmd) = &p.cmd {
            out.extend_from_slice(cmd);
        }
        self.img.held.insert(p.part, Held { w: p.w, h: p.h, width: p.width, tiled: p.tiled, hash: p.hash, build_no: self.build_no });
        (p.w, p.h)
    }

    fn discard(p: &Prepared) {
        if let Some(t) = &p.temp { let _ = std::fs::remove_file(t); }
    }

    fn prefetch(&mut self) {
        for part in self.view.wanted() {
            if self.held(part).is_some() || self.img.pending.contains(&part) { continue; }
            self.img.pending.insert(part);
            self.ask(part, false);
        }
    }

    fn arrived(&mut self, p: Prepared, redraw: bool) {
        if p.build_no != self.build_no { Self::discard(&p); return; }
        self.img.pending.remove(&p.part);
        if !self.fits(&p) || self.held(p.part).is_some() { Self::discard(&p); return; }
        log(&format!("prefetch {}", p.note));
        let part = p.part;
        let mut out = vec![];
        self.take(p, &mut out);
        write_out(&out);
        if redraw && !self.view.moving() && self.view.visible(part) { self.draw(); }
    }

    fn wait(&mut self, want: impl Fn(&Resp) -> bool) -> Option<Resp> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            match self.rx.recv_timeout(left).ok()? {
                Msg::Render(r) if want(&r) => return Some(r),
                Msg::Render(Resp::Page(p)) => self.arrived(p, false),
                m => self.stash.push_back(m),
            }
        }
    }

    /// The parts in view made sure of while the view rests: every missing one asked for at once, then waited for.
    fn ensure_sent(&mut self, parts: &[Part], out: &mut Vec<u8>) {
        if self.view.moving() { return; }
        let missing: Vec<Part> = parts.iter().copied().filter(|&p| self.held(p).is_none()).collect();
        if missing.is_empty() { return; }
        for &p in &missing {
            self.img.pending.remove(&p);
            self.ask(p, true);
        }
        let (build_no, width, tiled, dark) = (self.build_no, self.view.layout.width, self.view.tile.is_some(), self.dark);
        let mut left: HashSet<Part> = missing.into_iter().collect();
        while !left.is_empty() {
            let Some(r) = self.wait(|r| match r {
                Resp::Page(p) => left.contains(&p.part) && p.build_no == build_no && p.width == width && p.tiled == tiled && p.dark == dark,
                Resp::PageFailed { part, build_no: g } => left.contains(part) && *g == build_no,
                _ => false,
            }) else { break };
            match r {
                Resp::Page(p) => {
                    left.remove(&p.part);
                    log(&format!("now {}", p.note));
                    self.take(p, out);
                }
                Resp::PageFailed { part, .. } => { left.remove(&part); }
                _ => {}
            }
        }
    }

    // ---------- drawing ----------

    fn draw(&mut self) {
        let mut out = kitty::frame(self.tmux, true).into_bytes();
        out.extend_from_slice(std::mem::take(&mut self.img.queued).as_bytes());
        out.extend_from_slice(kitty::anchor_placement(self.tmux, self.ids.anchor).as_bytes());
        self.draw_pages(&mut out);
        self.draw_matches(&mut out);
        self.draw_marks(&mut out);
        self.free_far(&mut out);
        self.draw_outline(&mut out);
        self.draw_hints(&mut out);
        self.status(&mut out);
        out.extend_from_slice(kitty::frame(self.tmux, false).as_bytes());
        write_out(&out);
    }

    fn draw_pages(&mut self, out: &mut Vec<u8>) {
        let (cw, ch) = (self.view.size.cell_w(), self.view.size.cell_h());
        let v = self.view.view_rect();
        let parts = self.view.parts_in(v);
        let shown: HashSet<Part> = parts.iter().copied().collect();
        for p in self.img.placed.difference(&shown) {
            if let Some(&id) = self.img.of.get(p) { out.extend_from_slice(kitty::hide(self.tmux, id).as_bytes()); }
        }
        self.ensure_sent(&parts, out);
        for part in parts {
            // while moving, an image from the last build will do; a part not held at all is left out of the frame
            let Some((w, h)) = self.of_layout(part).map(|s| (s.w, s.h)) else {
                self.view.stats.skipped += 1;
                continue;
            };
            let Some(&id) = self.img.of.get(&part) else { continue };
            let r = self.view.part_rect(part);
            let (ix0, iy0) = (v.x0.max(r.x0), v.y0.max(r.y0));
            let (ix1, iy1) = (v.x1.min(r.x0 + w as i64), v.y1.min(r.y0 + h as i64));
            if ix1 <= ix0 || iy1 <= iy0 { continue; }
            let (dx, dy) = (ix0 - v.x0, iy0 - v.y0);
            out.extend_from_slice(kitty::child(self.tmux, self.ids.anchor, id, 1, dy / ch, dy % ch, dx / cw, dx % cw, ix0 - r.x0, iy0 - r.y0, ix1 - ix0, iy1 - iy0, PAGE_Z).as_bytes());
        }
        self.img.placed = shown;
    }

    /// A placement of a box image at its place in view.
    fn place_box(&self, id: u32, n: u32, at: InView, z: i32) -> String {
        kitty::child(self.tmux, self.ids.anchor, id, n, at.row, at.y_off, at.col, at.x_off, 0, 0, at.w, at.h, z)
    }

    fn draw_matches(&mut self, out: &mut Vec<u8>) {
        if self.search.placed {
            out.extend_from_slice(kitty::hide_all(self.tmux, self.match_ids.0).as_bytes());
            out.extend_from_slice(kitty::hide_all(self.tmux, self.match_ids.1).as_bytes());
            self.search.placed = false;
        }
        if self.search.matches.is_empty() { return; }
        let v = self.view.view_rect();
        let (first, last) = (self.view.layout.page_at(v.y0), self.view.layout.page_at(v.y1));
        let mut shown = vec![];
        for p in first..=last {
            for &i in self.search.on_page.get(&p).into_iter().flatten() {
                if let Some(at) = self.view.in_view(p, self.search.matches[i].rect) {
                    shown.push((i, at));
                }
            }
        }
        if shown.is_empty() { return; }
        if !self.search.sent {
            // one colour's image, the view's size: a crop of it serves every match of that colour
            let (w, h) = (self.view.view_w(), self.view.view_h());
            out.extend_from_slice(fill(self.tmux, self.match_ids.0, w, h, self.tone(self.look.mark.at(self.night))).as_bytes());
            out.extend_from_slice(fill(self.tmux, self.match_ids.1, w, h, self.tone(self.look.current.at(self.night))).as_bytes());
            self.search.sent = true;
        }
        for (n, (i, at)) in shown.into_iter().take(MATCHES_SHOWN).enumerate() {
            let (id, z) = if Some(i) == self.search.at { (self.match_ids.1, MARK_Z) } else { (self.match_ids.0, MATCH_Z) };
            out.extend_from_slice(self.place_box(id, n as u32 + 1, at, z).as_bytes());
        }
        self.search.placed = true;
    }

    fn draw_marks(&mut self, out: &mut Vec<u8>) {
        let (vw, vh, colour) = (self.view.view_w(), self.view.view_h(), self.tone(self.look.mark.at(self.night)));
        for i in 0..self.marks.len() {
            let m = &self.marks[i];
            let Some(at) = self.view.in_view(m.page, m.rect) else {
                out.extend_from_slice(kitty::hide(self.tmux, m.id).as_bytes());
                continue;
            };
            let id = m.id;
            if !m.sent {
                let (w, h) = self.view.px_size(m.page, m.rect);
                out.extend_from_slice(fill(self.tmux, id, w.min(vw), h.min(vh), colour).as_bytes());
                self.marks[i].sent = true;
            }
            out.extend_from_slice(self.place_box(id, 1, at, MARK_Z).as_bytes());
        }
    }

    fn free_far(&mut self, out: &mut Vec<u8>) {
        let f = self.view.focus_rect();
        let far: Vec<Part> = match self.view.tile {
            None => {
                let at = self.view.layout.page_at(f.y0);
                self.img.held.keys().copied().filter(|p| p.page.abs_diff(at) > KEEP_AROUND && !self.img.placed.contains(p)).collect()
            }
            Some(_) => {
                let keep: HashSet<Part> = self.view.parts_in(f.grown(self.view.view_w() / 2, self.view.view_h())).into_iter().collect();
                self.img.held.keys().copied().filter(|p| !keep.contains(p) && !self.img.placed.contains(p)).collect()
            }
        };
        for p in far {
            self.img.free(&mut self.ids, self.tmux, p);
        }
        out.extend_from_slice(std::mem::take(&mut self.img.queued).as_bytes());
    }

    fn status(&self, out: &mut Vec<u8>) {
        let (l, n) = (&self.look, self.night);
        let name = self.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let s = &self.search;
        let count = if s.words.is_empty() || (s.matches.is_empty() && s.seeking) {
            String::new()
        } else if s.matches.is_empty() {
            "No Results".into()
        } else {
            format!("{} of {}", s.at.map_or(0, |a| a + 1), s.matches.len())
        };
        let text = sgr(l.text.at(n), Colour::Default);
        let dim = sgr(l.dim.at(n), Colour::Default);
        let mut left: Vec<(String, String)> = vec![];
        if self.focus == Focus::Prompt {
            left.push((text.clone(), format!(" {}{}", if s.backward { '?' } else { '/' }, self.typed)));
            left.push((sgr(l.cursor.at(n), Colour::Default), "\u{2588}".into()));
            if !count.is_empty() { left.push((dim.clone(), format!("   {count}"))); }
        } else {
            left.push((format!("\x1b[1m{}", sgr(l.name_fg.at(n), l.name_bg.at(n))), format!(" {name} ")));
            left.push((text.clone(), format!("  {} / {}", self.view.here() + 1, self.sizes.len())));
            if self.view.zoom != 1.0 { left.push((dim.clone(), format!("   {:.0}%", self.view.zoom * 100.0))); }
            if !s.words.is_empty() { left.push((text.clone(), format!("   {}{}  {}", if s.backward { '?' } else { '/' }, s.words, count))); }
        }
        let said = self.said.as_ref().filter(|(_, until)| *until > Instant::now()).map(|(s, _)| format!(" {s} "));
        // vim's showcmd
        let keys = if self.focus == Focus::Page {
            format!("{}{}{}", self.count.map(|c| c.to_string()).unwrap_or_default(), if self.pending_g { "g" } else { "" }, self.pending_key.map(String::from).unwrap_or_default())
        } else {
            String::new()
        };
        let keys = if keys.is_empty() { String::new() } else { format!("{keys}  ") };
        let cols = self.view.size.cols as usize;
        let width = |t: &str| t.chars().map(cells).sum::<usize>();
        let right_w = (said.as_deref().map_or(0, width) + width(&keys)).min(cols);
        let mut room = cols - right_w;
        let _ = write!(out, "\x1b[{};1H", self.view.size.rows);
        for (style, t) in left {
            if room == 0 { break; }
            let w = width(&t).min(room);
            let _ = write!(out, "\x1b[0m{style}{}", if w < width(&t) { fit(&t, w) } else { t });
            room -= w;
        }
        let _ = write!(out, "\x1b[0m{}", " ".repeat(room));
        let mut right_room = right_w;
        if !keys.is_empty() {
            let w = width(&keys).min(right_room);
            let _ = write!(out, "{dim}{}\x1b[0m", fit(&keys, w));
            right_room -= w;
        }
        if let Some(said) = said {
            let style = format!("\x1b[1m{}", sgr(l.message_fg.at(n), l.message_bg.at(n)));
            let _ = write!(out, "{style}{}", fit(&said, right_room));
        }
        out.extend_from_slice(b"\x1b[0m");
    }

    // ---------- keys ----------

    fn key(&mut self, k: K) {
        // the second key of m, ' or `, Z, [ or ]
        if let Some(first) = self.pending_key.take() {
            self.count = None;
            match (first, k) {
                ('Z', K::Char('Z' | 'Q')) => self.quit = true,
                ('m', K::Char(c)) if c.is_ascii_alphabetic() => self.set_mark(c),
                ('\'' | '`', K::Char('\'' | '`')) => self.swap_jump(),
                ('\'' | '`', K::Char(c)) if c.is_ascii_alphabetic() => self.go_mark(c),
                ('[', K::Char('[')) => self.section_step(-1),
                (']', K::Char(']')) => self.section_step(1),
                _ => {}
            }
            return self.draw();
        }
        let was_g = self.pending_g;
        self.pending_g = false;
        if let K::Char(c @ '0'..='9') = k {
            if c != '0' || self.count.is_some() {
                self.count = Some(self.count.unwrap_or(0).saturating_mul(10).saturating_add(c.to_digit(10).unwrap() as usize));
                return self.draw();
            }
        }
        let count = self.count.take();
        let half = ((self.view.size.rows as i64 - 1) / 2).max(1);
        let screen = (self.view.size.rows as i64 - 3).max(1);
        let step = self.settings.scroll_rows * self.view.size.cell_h();
        let page_top = |app: &Self, n: usize| app.view.layout.tops[(n.max(1) - 1).min(app.sizes.len() - 1)];
        match k {
            K::Char('q') | K::Ctrl('c') => self.quit = true,
            K::Char('r') => { self.stamp = None; self.reload(); }
            K::Ctrl('l') => self.resend(),
            K::Char('j') | K::Down | K::Ctrl('e') => self.cut_by(0, step),
            K::Char('k') | K::Up | K::Ctrl('y') => self.cut_by(0, -step),
            K::Char('h') | K::Left => self.cut_by(-step, 0),
            K::Char('l') | K::Right => self.cut_by(step, 0),
            K::Char('d') | K::Ctrl('d') => self.glide(half),
            K::Char('u') | K::Ctrl('u') => self.glide(-half),
            K::Char(' ') | K::Ctrl('f') | K::PageDown => self.glide(screen),
            K::Char('b') | K::Ctrl('b') | K::PageUp => self.glide(-screen),
            K::Char('G') => match count {
                Some(n) => self.jump_to(page_top(self, n)),
                None => self.jump_to(self.view.max_offset()),
            },
            K::Char('g') if was_g => match count {
                Some(n) => self.jump_to(page_top(self, n)),
                None => self.jump_to(0),
            },
            K::Char('g') => { self.pending_g = true; self.count = count; self.draw(); }
            K::Char('+' | '=') => self.zoom_step(true),
            K::Char('-') => self.zoom_step(false),
            K::Char('0') => self.fit_width(),
            K::Char('z') => self.whole_page(),
            K::Char('i') => self.toggle_dark(),
            K::Char('t') => self.toggle_outline(),
            K::Char('/') => self.open_prompt(false),
            K::Char('?') => self.open_prompt(true),
            K::Char(c @ ('Z' | 'm' | '\'' | '`' | '[' | ']')) => { self.pending_key = Some(c); self.count = count; self.draw(); }
            K::Char('f') => self.start_hints(),
            K::Char('n') => self.step(1),
            K::Char('N') => self.step(-1),
            K::Esc => self.end_search(),
            K::Ctrl('o') => self.jump(true),
            K::Ctrl('i') => self.jump(false),
            K::Wheel(n) => self.wheel(0, n),
            K::WheelX(n) => self.wheel(n, 0),
            _ => {}
        }
    }

    fn handle(&mut self, m: Msg) {
        match m {
            Msg::Input(Event::Key(e)) if e.kind == KeyEventKind::Press => {
                if self.focus == Focus::Prompt { return self.prompt_key(e); }
                if self.focus == Focus::Hints { return self.hint_key(e); }
                let k = match e.code {
                    KeyCode::Char(c) if e.modifiers.contains(KeyModifiers::CONTROL) => K::Ctrl(c),
                    KeyCode::Char(c) => K::Char(c),
                    KeyCode::Tab => K::Ctrl('i'), // a terminal sends Ctrl-i as Tab
                    KeyCode::Enter => K::Enter,
                    KeyCode::Esc => K::Esc,
                    KeyCode::Up => K::Up,
                    KeyCode::Down => K::Down,
                    KeyCode::Left => K::Left,
                    KeyCode::Right => K::Right,
                    KeyCode::PageUp => K::PageUp,
                    KeyCode::PageDown => K::PageDown,
                    _ => K::Other,
                };
                if self.focus == Focus::Outline { self.outline_key(k) } else { self.key(k) }
                log(&format!("key {:?} → page {}, zoom {:.2}", k, self.view.here() + 1, self.view.zoom));
            }
            // a click or a scroll leaves the labels, then acts as usual (mac/Frame/Hints.swift)
            Msg::Input(Event::Mouse(e)) if self.focus == Focus::Hints && !matches!(e.kind, MouseEventKind::Moved | MouseEventKind::Drag(_) | MouseEventKind::Up(_)) => {
                self.end_hints_for(if matches!(e.kind, MouseEventKind::Down(_)) { "a click" } else { "a scroll" });
                self.handle(Msg::Input(Event::Mouse(e)));
            }
            Msg::Input(Event::Mouse(e)) => match e.kind {
                MouseEventKind::ScrollDown => self.key(K::Wheel(1)),
                MouseEventKind::ScrollUp => self.key(K::Wheel(-1)),
                MouseEventKind::ScrollRight => self.key(K::WheelX(1)),
                MouseEventKind::ScrollLeft => self.key(K::WheelX(-1)),
                MouseEventKind::Down(MouseButton::Left) => self.click(e.column, e.row),
                _ => {}
            },
            Msg::Input(Event::Resize(..)) => self.resize(),
            Msg::Input(_) => {}
            Msg::FileChanged => self.reload_at = Some(Instant::now() + Duration::from_millis(250)),
            Msg::Sync { line, tex, pane } => {
                if pane.is_some() { self.editor_pane = pane; }
                self.sync(line, tex, 0);
            }
            Msg::Said(s) => self.say(s),
            Msg::Night(n) => self.set_night(n),
            Msg::Render(Resp::Page(p)) => self.arrived(p, true),
            Msg::Render(Resp::Found { search_no, matches, done }) if search_no == self.search.no => self.found(matches, done),
            Msg::Render(Resp::Opened { build_no, sizes, outline }) if self.opening.as_ref().is_some_and(|o| o.build_no == build_no) => {
                let Opening { stamp: st, asked: t0, .. } = self.opening.take().unwrap();
                self.opened(build_no, st, sizes, outline, t0);
            }
            Msg::Render(Resp::OpenFailed { build_no, .. }) if self.opening.as_ref().is_some_and(|o| o.build_no == build_no) => self.opening = None,
            Msg::Render(_) => {}
        }
    }

    pub fn run(&mut self) {
        self.start();
        while !self.quit && !crate::stopped() {
            let now = Instant::now();
            let mut timeout = Duration::from_millis(100);
            if let Some(t) = self.view.next_frame(now) { timeout = timeout.min(t); }
            for t in [self.reload_at, self.resend_at, self.waiting_sync.as_ref().map(|w| w.at), self.script.front().map(|s| s.0)].into_iter().flatten() {
                timeout = timeout.min(t.saturating_duration_since(now));
            }
            if let Some(t) = self.marks.iter().map(|m| m.until).min() { timeout = timeout.min(t.saturating_duration_since(now)); }
            if let Some((_, t)) = &self.said { timeout = timeout.min(t.saturating_duration_since(now)); }
            let msg = match self.stash.pop_front() {
                Some(m) => Some(m),
                None => match self.rx.recv_timeout(timeout) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
            };
            if let Some(m) = msg { self.handle(m); }
            let now = Instant::now();
            if self.view.next_frame(now).is_some_and(|t| t.is_zero()) { self.tick(); }
            if self.resend_at.is_some_and(|t| t <= now) { self.resend_at = None; self.resend(); }
            if self.reload_at.is_some_and(|t| t <= now) {
                if synctex::busy(&self.path) { self.reload_at = Some(now + Duration::from_millis(250)) } else { self.reload_at = None; self.reload(); }
            }
            if self.waiting_sync.as_ref().is_some_and(|w| w.at <= now) {
                let w = self.waiting_sync.take().unwrap();
                self.sync(w.line, w.tex, w.tries);
            }
            let (gone, kept): (Vec<Mark>, Vec<Mark>) = self.marks.drain(..).partition(|m| m.until <= now);
            self.marks = kept;
            for m in &gone {
                self.free_mark(m);
            }
            let said_over = self.said.as_ref().is_some_and(|(_, t)| *t <= now);
            if said_over { self.said = None; }
            if !gone.is_empty() || said_over { self.draw(); }
            while self.script.front().is_some_and(|(t, _)| *t <= now) {
                let (_, c) = self.script.pop_front().unwrap();
                let k = match c {
                    '>' => K::Wheel(1),
                    '<' => K::Wheel(-1),
                    ')' => K::WheelX(1),
                    '(' => K::WheelX(-1),
                    '[' => K::Ctrl('o'),
                    ']' => K::Ctrl('i'),
                    c => K::Char(c),
                };
                self.key(k);
                log(&format!("key {} → page {}, offset {}, {}, zoom {:.2}", c, self.view.here() + 1, self.view.offset, self.view.offset_x, self.view.zoom));
            }
        }
        keep_place(&self.path, self.view.place(), self.view.zoom);
        self.free_own();
    }

    /// Every image of this reader freed, and only those: in tmux other panes' images share the terminal.
    fn free_own(&mut self) {
        let mut out = String::new();
        for &id in self.ids.in_use().chain(std::iter::once(&self.ids.anchor)) {
            out += &kitty::free(self.tmux, id);
        }
        write_out(out.as_bytes());
        // images queued as temporary files the terminal never read (a hidden tmux pane, a quit mid-build)
        let prefix = format!("tty-graphics-protocol-proof-term-rs-{}-", std::process::id());
        for e in std::fs::read_dir(std::env::temp_dir()).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) { let _ = std::fs::remove_file(e.path()); }
        }
    }
}
