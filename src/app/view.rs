//! The view: the terminal's size, the column of pages laid out at a zoom, where the view is in the column and where it
//! is heading, and the motion between. Geometry only: drawing, asking for pages and logging are the reader's.

use std::time::{Duration, Instant};

use crate::{
    geom::{Px, Rect},
    kitty::ANCHOR_ROW,
    layout::Layout,
    render::Part,
};

const GLIDE: f64 = 0.18;
const CHASE: f64 = 0.06;
const FRAME: Duration = Duration::from_millis(8);
/// Proof's zoom levels, Chrome's (Sources/Proof/Reader.swift), as multiples of the width-fitted page.
const LEVELS: [f64; 23] = [0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 12.0, 16.0, 20.0];
const WHOLE_MAX: i64 = 6_000_000;
const TILE: i64 = 1024;
const PREFETCH: usize = 2;

#[derive(Clone, Copy, PartialEq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
    pub xpx: u16,
    pub ypx: u16,
}

impl Size {
    pub fn cell_w(&self) -> i64 { self.xpx.checked_div(self.cols).unwrap_or(0) as i64 }
    pub fn cell_h(&self) -> i64 { self.ypx.checked_div(self.rows).unwrap_or(0) as i64 }
    pub fn now() -> Option<Size> {
        let w = crossterm::terminal::window_size().ok()?;
        Some(Size { cols: w.columns, rows: w.rows, xpx: w.width, ypx: w.height })
    }
}

/// A page and a point on it, as fractions of the page's width and height.
#[derive(Clone, Copy, Debug)]
pub(super) struct Place {
    pub(super) page: usize,
    pub(super) fx: f64,
    pub(super) fy: f64,
}

/// A motion's frames, its slowest frame in ms, its start, its kind ("" when none), the parts left out of its frames.
#[derive(Clone, Copy)]
pub(super) struct Stats {
    pub(super) frames: u32,
    pub(super) worst: f64,
    pub(super) start: Instant,
    pub(super) kind: &'static str,
    pub(super) skipped: u32,
}

enum Motion { None, Glide { from: (f64, f64), start: Instant }, Chase }

/// A box of a page cut to the view: the cell it starts in and the pixel offset in that cell, and its size in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct InView {
    pub(super) row: i64,
    pub(super) y_off: i64,
    pub(super) col: i64,
    pub(super) x_off: i64,
    pub(super) w: i64,
    pub(super) h: i64,
}

/// The zoom kept within Proof's levels.
pub(super) fn clamp_zoom(z: f64) -> f64 { z.clamp(LEVELS[0], LEVELS[LEVELS.len() - 1]) }

/// The next zoom level, one within 5% passed over (Sources/Proof/Reader.swift).
pub(super) fn next_level(now: f64, bigger: bool) -> f64 {
    if bigger {
        LEVELS.iter().copied().find(|&l| l > now * 1.05).unwrap_or(LEVELS[LEVELS.len() - 1])
    } else {
        LEVELS.iter().rev().copied().find(|&l| l < now / 1.05).unwrap_or(LEVELS[0])
    }
}

pub(super) struct View {
    pub(super) size: Size,
    /// The outline is open: it takes the columns left of the pages.
    pub(super) outline_open: bool,
    pub(super) layout: Layout,
    pub(super) zoom: f64,
    pub(super) tile: Option<i64>,
    pub(super) offset: i64,
    pub(super) target: i64,
    pub(super) offset_x: i64,
    pub(super) target_x: i64,
    motion: Motion,
    exact: (f64, f64),
    last_tick: Instant,
    pub(super) stats: Stats,
}

impl View {
    pub(super) fn new(size: Size, sizes: &[(f32, f32)], gap: i64) -> View {
        let now = Instant::now();
        View {
            size,
            outline_open: false,
            layout: Layout::new(sizes, 1, gap),
            zoom: 1.0,
            tile: None,
            offset: 0,
            target: 0,
            offset_x: 0,
            target_x: 0,
            motion: Motion::None,
            exact: (0.0, 0.0),
            last_tick: now,
            stats: Stats { frames: 0, worst: 0.0, start: now, kind: "", skipped: 0 },
        }
    }

    /// The outline's width in cells, its border included.
    pub(super) fn outline_w(&self) -> i64 { (self.size.cols as i64 / 3).clamp(12, 36) }
    pub(super) fn anchor_col(&self) -> i64 { if self.outline_open { self.outline_w() + 1 } else { 1 } }
    pub(super) fn view_w(&self) -> i64 { ((self.size.cols as i64 - self.anchor_col() - 1).max(1) * self.size.cell_w()).max(1) }
    pub(super) fn view_h(&self) -> i64 { ((self.size.rows as i64 - 1 - ANCHOR_ROW) * self.size.cell_h()).max(1) }
    /// The pages' width in pixels, at the zoom.
    pub(super) fn wide(&self) -> i64 { self.layout.width as i64 }
    pub(super) fn moving(&self) -> bool { !matches!(self.motion, Motion::None) }
    pub(super) fn here(&self) -> usize { self.layout.page_at(self.offset + self.view_h() / 3) }
    pub(super) fn max_offset(&self) -> i64 { self.layout.max_offset(self.view_h()) }
    pub(super) fn clamped(&self, y: i64) -> i64 { y.clamp(0, self.max_offset()) }
    pub(super) fn clamp_x(&self, x: i64) -> i64 { x.clamp(0, (self.wide() - self.view_w()).max(0)) }

    /// Lays the pages out at the view's width times the zoom; true when they went into tiles or out of them.
    pub(super) fn relayout(&mut self, sizes: &[(f32, f32)], gap: i64) -> bool {
        let w = (self.view_w() as f64 * self.zoom).round().max(1.0) as u32;
        self.layout = Layout::new(sizes, w, gap);
        let tallest = self.layout.heights.iter().copied().max().unwrap_or(0);
        let tile = (w as i64 * tallest > WHOLE_MAX).then_some(TILE);
        let changed = tile != self.tile;
        self.tile = tile;
        changed
    }

    /// The view's offset, or its target while it moves.
    fn heading(&self) -> (i64, i64) {
        if self.moving() { (self.target_x, self.target) } else { (self.offset_x, self.offset) }
    }

    /// The view's rectangle in the column at an offset; pages narrower than the view are centred.
    pub(super) fn rect_at(&self, ox: i64, oy: i64) -> Px {
        let x0 = if self.wide() <= self.view_w() { -(self.view_w() - self.wide()) / 2 } else { ox };
        Px { x0, y0: oy, x1: x0 + self.view_w(), y1: oy + self.view_h() }
    }
    pub(super) fn view_rect(&self) -> Px { self.rect_at(self.offset_x, self.offset) }
    /// The view's rectangle where it is heading.
    pub(super) fn focus_rect(&self) -> Px {
        let (x, y) = self.heading();
        self.rect_at(x, y)
    }

    pub(super) fn place_at(&self, vx: i64, vy: i64) -> Place {
        let v = self.view_rect();
        let y = v.y0 + vy;
        let p = self.layout.page_at(y);
        Place { page: p, fx: (v.x0 + vx) as f64 / self.wide().max(1) as f64, fy: (y - self.layout.tops[p]) as f64 / self.layout.heights[p].max(1) as f64 }
    }
    /// The place at the middle of the view's top edge.
    pub(super) fn place(&self) -> Place { self.place_at(self.view_w() / 2, 0) }

    /// Whether two places are on one page and within a pixel of each other.
    pub(super) fn same_place(&self, a: Place, b: Place) -> bool {
        let (h, w) = (self.layout.heights[b.page] as f64, self.wide() as f64);
        a.page == b.page && ((a.fy - b.fy) * h).abs() < 1.0 && ((a.fx - b.fx) * w).abs() < 1.0
    }

    /// The view at rest at an offset.
    fn settle(&mut self, x: i64, y: i64) {
        self.offset = y;
        self.offset_x = x;
        self.target = y;
        self.target_x = x;
    }

    /// The view moved at once so that a place comes under a point of it. The motion must be stopped first.
    pub(super) fn put(&mut self, at: Place, vx: i64, vy: i64) {
        let p = at.page.min(self.layout.tops.len() - 1);
        let y = self.clamped(self.layout.tops[p] + (self.layout.heights[p] as f64 * at.fy).round() as i64 - vy);
        let x = self.clamp_x((self.wide() as f64 * at.fx).round() as i64 - vx);
        self.settle(x, y);
    }

    /// The view moved at once by pixels. The motion must be stopped first.
    pub(super) fn cut_by(&mut self, dx: i64, dy: i64) {
        let y = self.clamped(self.offset + dy);
        let x = self.clamp_x(self.offset_x + dx);
        self.settle(x, y);
    }

    /// A box of page `p`, in the column's pixels, put a third of the way down, and brought into view across when it is
    /// not. The motion must be stopped first.
    pub(super) fn reveal(&mut self, p: usize, b: Px, across: bool) {
        let k = self.layout.scales[p] as f64;
        let y = self.clamped(b.y0 - self.view_h() / 3);
        let x = if across { self.offset_x } else { self.clamp_x(b.x0 - (40.0 * k) as i64) };
        self.settle(x, y);
    }

    /// A box in page `p`'s points as the column's pixels.
    pub(super) fn column_px(&self, p: usize, r: Rect) -> Px {
        let k = self.layout.scales[p] as f64;
        Px { x0: (r.x * k) as i64, y0: self.layout.y_of(p, r.y), x1: ((r.x + r.w) * k) as i64, y1: self.layout.y_of(p, r.y + r.h) }
    }

    /// The page under the middle of a cell and the point there in its points; None off the pages.
    pub(super) fn point_at(&self, col: u16, row: u16) -> Option<(usize, f64, f64)> {
        let (cw, ch) = (self.size.cell_w(), self.size.cell_h());
        let px = (col as i64 - self.anchor_col()) * cw + cw / 2;
        let py = (row as i64 - ANCHOR_ROW) * ch + ch / 2;
        if px < 0 || py < 0 || px >= self.view_w() { return None; }
        let v = self.view_rect();
        let (x, y) = (v.x0 + px, v.y0 + py);
        if x < 0 || x >= self.wide() { return None; }
        let p = self.layout.page_at(y);
        if y >= self.layout.tops[p] + self.layout.heights[p] { return None; }
        let k = self.layout.scales[p] as f64;
        Some((p, x as f64 / k, (y - self.layout.tops[p]) as f64 / k))
    }

    /// A box in page points as whole pixels at the zoom, one at least each way.
    pub(super) fn px_size(&self, page: usize, r: Rect) -> (i64, i64) {
        let k = self.layout.scales[page] as f64;
        ((r.w * k).round().max(1.0) as i64, (r.h * k).round().max(1.0) as i64)
    }

    /// A box in page points cut to the view; None if unseen.
    pub(super) fn in_view(&self, page: usize, r: Rect) -> Option<InView> {
        let (cw, ch, vw, vh) = (self.size.cell_w(), self.size.cell_h(), self.view_w(), self.view_h());
        let v = self.view_rect();
        let k = self.layout.scales[page] as f64;
        let (x, y) = ((r.x * k).round() as i64 - v.x0, self.layout.tops[page] + (r.y * k).round() as i64 - v.y0);
        let (w, h) = self.px_size(page, r);
        let (dx, dy) = (x.max(0), y.max(0));
        let (sw, sh) = ((x + w).min(vw) - dx, (y + h).min(vh) - dy);
        (sw > 0 && sh > 0).then_some(InView { row: dy / ch, y_off: dy % ch, col: dx / cw, x_off: dx % cw, w: sw, h: sh })
    }

    // ---------- pages and tiles ----------

    /// The pages or tiles that meet a rectangle of the column.
    pub(super) fn parts_in(&self, r: Px) -> Vec<Part> {
        let mut out = vec![];
        let (x0, x1, y0, y1) = (r.x0.max(0), r.x1.min(self.wide()), r.y0, r.y1);
        if x1 <= x0 { return out; }
        for p in 0..self.layout.tops.len() {
            let (top, h) = (self.layout.tops[p], self.layout.heights[p]);
            if top + h <= y0 { continue; }
            if top >= y1 { break; }
            match self.tile {
                None => out.push(Part { page: p, row: 0, col: 0 }),
                Some(t) => {
                    for row in (y0.max(top) - top) / t..=(y1.min(top + h) - 1 - top) / t {
                        for col in x0 / t..=(x1 - 1) / t {
                            out.push(Part { page: p, row: row as u32, col: col as u32 });
                        }
                    }
                }
            }
        }
        out
    }

    /// A page's or tile's rectangle in the column.
    pub(super) fn part_rect(&self, part: Part) -> Px {
        let (top, h, w) = (self.layout.tops[part.page], self.layout.heights[part.page], self.wide());
        match self.tile {
            None => Px { x0: 0, y0: top, x1: w, y1: top + h },
            Some(t) => {
                let (x, y) = (part.col as i64 * t, part.row as i64 * t);
                Px { x0: x, y0: top + y, x1: x + t.min(w - x), y1: top + y + t.min(h - y) }
            }
        }
    }

    /// The tile's rectangle in its page's pixels, for the render thread.
    pub(super) fn tile_of(&self, part: Part) -> Option<Px> {
        self.tile?;
        let r = self.part_rect(part);
        let top = self.layout.tops[part.page];
        Some(Px { x0: r.x0, y0: r.y0 - top, x1: r.x1, y1: r.y1 - top })
    }

    pub(super) fn visible(&self, part: Part) -> bool { self.parts_in(self.view_rect()).contains(&part) }

    /// The parts to have ready around where the view is heading, the nearest to its middle first.
    pub(super) fn wanted(&self) -> Vec<Part> {
        let f = self.focus_rect();
        let mut parts = match self.tile {
            None => {
                let here = self.layout.page_at(f.y0);
                (here.saturating_sub(PREFETCH)..=(here + PREFETCH).min(self.layout.tops.len() - 1)).map(|p| Part { page: p, row: 0, col: 0 }).collect()
            }
            Some(_) => self.parts_in(f.grown(self.view_w() / 4, self.view_h() / 2)),
        };
        let (cx, cy) = ((f.x0 + f.x1) / 2, (f.y0 + f.y1) / 2);
        parts.sort_by_key(|&p| {
            let r = self.part_rect(p);
            (r.x0 + r.w() / 2 - cx).abs() + (r.y0 + r.h() / 2 - cy).abs()
        });
        parts
    }

    // ---------- motion ----------

    /// A glide to a height; false when the view is there already.
    pub(super) fn glide_to(&mut self, y: i64) -> bool {
        let x = self.heading().0;
        self.target = self.clamped(y);
        self.target_x = x;
        if self.target == self.offset && self.target_x == self.offset_x { return false; }
        self.motion = Motion::Glide { from: (self.offset_x as f64, self.offset as f64), start: Instant::now() };
        self.begin("glide");
        true
    }

    /// A glide by rows from where the view is heading; false when the view is there already.
    pub(super) fn glide(&mut self, rows: i64) -> bool { self.glide_to(self.heading().1 + rows * self.size.cell_h()) }

    /// The trackpad's ticks, `rows` rows each, chased; false when the view is there already.
    pub(super) fn wheel(&mut self, dx: i64, dy: i64, rows: i64) -> bool {
        let (bx, by) = self.heading();
        let step = rows * self.size.cell_h();
        self.target = self.clamped(by + dy * step);
        self.target_x = self.clamp_x(bx + dx * step);
        if self.target == self.offset && self.target_x == self.offset_x { return false; }
        if !matches!(self.motion, Motion::Chase) {
            self.exact = (self.offset_x as f64, self.offset as f64);
            self.motion = Motion::Chase;
            self.begin("chase");
        }
        true
    }

    fn begin(&mut self, kind: &'static str) {
        if self.stats.kind.is_empty() {
            self.stats = Stats { frames: 0, worst: 0.0, start: Instant::now(), kind, skipped: 0 };
        }
        self.last_tick = Instant::now() - FRAME;
    }

    /// The motion stopped; the stats of the one that ran, if one did.
    pub(super) fn stop(&mut self) -> Option<Stats> {
        self.motion = Motion::None;
        if self.stats.kind.is_empty() { return None; }
        let s = self.stats;
        self.stats.kind = "";
        Some(s)
    }

    /// The time to the next frame while the view moves, zero when it is due.
    pub(super) fn next_frame(&self, now: Instant) -> Option<Duration> {
        self.moving().then(|| FRAME.saturating_sub(now.duration_since(self.last_tick)))
    }

    /// One frame of the motion.
    pub(super) fn step(&mut self, now: Instant) {
        match self.motion {
            Motion::None => return,
            Motion::Glide { from, start } => {
                let p = (now.duration_since(start).as_secs_f64() / GLIDE).min(1.0);
                let e = 1.0 - (1.0 - p).powi(3);
                self.offset_x = (from.0 + (self.target_x as f64 - from.0) * e).round() as i64;
                self.offset = (from.1 + (self.target as f64 - from.1) * e).round() as i64;
                if p >= 1.0 { self.offset = self.target; self.offset_x = self.target_x; self.motion = Motion::None; }
            }
            Motion::Chase => {
                let k = 1.0 - (-now.duration_since(self.last_tick).as_secs_f64() / CHASE).exp();
                self.exact.0 += (self.target_x as f64 - self.exact.0) * k;
                self.exact.1 += (self.target as f64 - self.exact.1) * k;
                self.offset_x = self.exact.0.round() as i64;
                self.offset = self.exact.1.round() as i64;
                if (self.target as f64 - self.exact.1).abs() < 0.5 && (self.target_x as f64 - self.exact.0).abs() < 0.5 {
                    self.offset = self.target;
                    self.offset_x = self.target_x;
                    self.motion = Motion::None;
                }
            }
        }
        self.last_tick = now;
    }
}
