//! SyncTeX both ways, by TeX Live's own parser compiled in (synctex/), as Proof does (Sources/Proof/SyncTeX.swift).

use std::ffi::{c_char, c_float, c_int, c_long, CStr, CString};
use std::path::{Path, PathBuf};

use crate::geom::Rect;

#[allow(non_camel_case_types)]
type scanner = *mut std::ffi::c_void;
#[allow(non_camel_case_types)]
type node = *mut std::ffi::c_void;

unsafe extern "C" {
    fn synctex_scanner_new_with_output_file(output: *const c_char, build_directory: *const c_char, parse: c_int) -> scanner;
    fn synctex_scanner_free(s: scanner) -> c_int;
    fn synctex_display_query(s: scanner, name: *const c_char, line: c_int, column: c_int, page_hint: c_int) -> c_long;
    fn synctex_edit_query(s: scanner, page: c_int, h: c_float, v: c_float) -> c_long;
    fn synctex_scanner_next_result(s: scanner) -> node;
    fn synctex_scanner_get_name(s: scanner, tag: c_int) -> *const c_char;
    fn synctex_node_page(n: node) -> c_int;
    fn synctex_node_tag(n: node) -> c_int;
    fn synctex_node_line(n: node) -> c_int;
    fn synctex_node_box_visible_h(n: node) -> c_float;
    fn synctex_node_box_visible_v(n: node) -> c_float;
    fn synctex_node_box_visible_width(n: node) -> c_float;
    fn synctex_node_box_visible_height(n: node) -> c_float;
    fn synctex_node_box_visible_depth(n: node) -> c_float;
}

/// A source line's box; `page` is 1-based.
#[derive(Clone, Copy, Debug)]
pub struct Box {
    pub page: usize,
    pub rect: Rect,
}

pub fn has_data(pdf: &Path) -> bool {
    let stem = pdf.with_extension("");
    let s = stem.to_string_lossy();
    Path::new(&format!("{s}.synctex.gz")).exists() || Path::new(&format!("{s}.synctex")).exists()
}

/// TeX writes .synctex(busy) while a build runs.
/// TeX is writing (its .synctex(busy) is there). One a minute old is left from a build that was killed.
pub fn busy(pdf: &Path) -> bool {
    let f = format!("{}.synctex(busy)", pdf.with_extension("").to_string_lossy());
    std::fs::metadata(f).ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age < std::time::Duration::from_secs(60))
}

struct Scanner(scanner);
impl Scanner {
    fn new(pdf: &Path) -> Option<Scanner> {
        let c = CString::new(pdf.to_string_lossy().as_bytes()).ok()?;
        let s = unsafe { synctex_scanner_new_with_output_file(c.as_ptr(), std::ptr::null(), 1) };
        if s.is_null() { None } else { Some(Scanner(s)) }
    }
}
impl Drop for Scanner {
    fn drop(&mut self) { unsafe { synctex_scanner_free(self.0) }; }
}

/// A source line's boxes. The parser's visible box applies the offset and magnification; its v is the baseline.
pub fn forward(pdf: &Path, tex: &str, line: usize) -> Vec<Box> {
    let Some(s) = Scanner::new(pdf) else { return vec![] };
    let Ok(name) = CString::new(tex) else { return vec![] };
    let mut boxes = vec![];
    unsafe {
        if synctex_display_query(s.0, name.as_ptr(), line as c_int, 0, 0) <= 0 {
            return boxes;
        }
        loop {
            let n = synctex_scanner_next_result(s.0);
            if n.is_null() {
                break;
            }
            let page = synctex_node_page(n);
            let (h, v, w) = (synctex_node_box_visible_h(n) as f64, synctex_node_box_visible_v(n) as f64, synctex_node_box_visible_width(n) as f64);
            let (up, down) = (synctex_node_box_visible_height(n) as f64, synctex_node_box_visible_depth(n) as f64);
            if page > 0 {
                boxes.push(Box { page: page as usize, rect: Rect { x: h, y: v - up, w, h: up + down } });
            }
        }
    }
    boxes
}

/// The page to show for a line and the boxes to mark there, in reading order: Proof's pickBoxes
/// (Sources/Proof/SyncTeX.swift). For a line during which TeX finished a page, its report names that page's furniture
/// (text block, head, foot, a figure) and none of the line's text, which is on the next page; such a page is passed
/// over.
pub fn pick(boxes: &[Box], page_size: impl Fn(usize) -> Option<(f64, f64)>) -> Option<(usize, Vec<Rect>)> {
    let height = |p: usize| page_size(p).map(|s| s.1).unwrap_or(792.0);
    let furniture = |b: &Box| b.rect.h < 1.0 || b.rect.h > height(b.page) / 4.0;
    let finished: std::collections::HashSet<usize> = boxes.iter().filter(|b| furniture(b)).map(|b| b.page).collect();
    let mut block: std::collections::HashMap<usize, (f64, f64)> = std::collections::HashMap::new();
    for b in boxes.iter().filter(|b| b.rect.h > height(b.page) / 4.0) {
        let e = block.entry(b.page).or_insert((b.rect.y, b.rect.y + b.rect.h));
        e.0 = e.0.min(b.rect.y);
        e.1 = e.1.max(b.rect.y + b.rect.h);
    }
    let outside = |b: &Box| block.get(&b.page).is_some_and(|&(top, bottom)| b.rect.y >= bottom || b.rect.y + b.rect.h <= top);
    let lines: Vec<&Box> = boxes.iter().filter(|b| !furniture(b) && !outside(b)).collect();
    let clean: Vec<&Box> = lines.iter().copied().filter(|b| !finished.contains(&b.page)).collect();
    let usable = if clean.is_empty() { lines } else { clean };
    let Some(page) = usable.iter().map(|b| b.page).min() else {
        // only furniture: its page, unmarked (h 0)
        return boxes.first().map(|b| (b.page, vec![Rect { h: 0.0, ..b.rect }]));
    };
    let half = page_size(page).map(|s| s.0).unwrap_or(612.0) / 2.0;
    let mut rects: Vec<Rect> = vec![];
    for b in usable.iter().filter(|b| b.page == page) {
        if !rects.contains(&b.rect) {
            rects.push(b.rect);
        }
    }
    rects.sort_by(|a, b| ((a.x >= half) as u8).cmp(&((b.x >= half) as u8)).then(a.y.total_cmp(&b.y)));
    Some((page, rects))
}

/// A point's source file and line (page 1-based, points from the top left). TeX's paths may hold a /./.
pub fn backward(pdf: &Path, page: usize, x: f64, y: f64) -> Option<(PathBuf, usize)> {
    let s = Scanner::new(pdf)?;
    unsafe {
        if synctex_edit_query(s.0, page as c_int, x as c_float, y as c_float) <= 0 {
            return None;
        }
        let n = synctex_scanner_next_result(s.0);
        if n.is_null() {
            return None;
        }
        let name = synctex_scanner_get_name(s.0, synctex_node_tag(n));
        if name.is_null() {
            return None;
        }
        let line = synctex_node_line(n);
        let name = CStr::from_ptr(name).to_string_lossy().to_string();
        let raw = if name.starts_with('/') { PathBuf::from(name) } else { pdf.parent()?.join(name) };
        // tidied without touching the disk
        let mut file = PathBuf::new();
        for c in raw.components() {
            match c {
                std::path::Component::CurDir => {}
                std::path::Component::ParentDir => { file.pop(); }
                c => file.push(c),
            }
        }
        (line > 0).then_some((file, line as usize))
    }
}
