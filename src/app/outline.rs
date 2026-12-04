//! The outline beside the pages: t opens it, the section being read is chosen as the view moves, Enter goes to one.

use std::collections::HashSet;

use super::{fit, App, Focus, K};
use crate::{config::{sgr, Colour}, log, render::Entry};

/// Room above a chosen section's heading, in points (Sources/Proof/Reader.swift).
const HEADING_ROOM: f64 = 12.0;

#[derive(Default)]
pub(super) struct Outline {
    pub(super) entries: Vec<Entry>,
    pub(super) folded: HashSet<usize>,
    pub(super) chosen: usize,
    pub(super) top: usize,
    pub(super) drawn: Option<String>,
}

impl App {
    /// The entries shown: all but those inside a folded one.
    pub(super) fn outline_rows(&self) -> Vec<usize> {
        let mut out = vec![];
        let mut inside: Option<usize> = None;
        for (i, e) in self.outline.entries.iter().enumerate() {
            if let Some(l) = inside { if e.level > l { continue } else { inside = None } }
            out.push(i);
            if self.outline.folded.contains(&i) { inside = Some(e.level); }
        }
        out
    }

    fn has_children(&self, i: usize) -> bool {
        self.outline.entries.get(i + 1).is_some_and(|n| n.level > self.outline.entries[i].level)
    }

    fn parent(&self, i: usize) -> Option<usize> {
        let l = self.outline.entries[i].level;
        (0..i).rev().find(|&j| self.outline.entries[j].level < l)
    }

    /// Where an entry goes, in the column's pixels.
    fn entry_y(&self, i: usize) -> Option<(usize, i64)> {
        let (p, y) = self.outline.entries[i].to?;
        if p >= self.sizes.len() { return None; }
        Some((p, self.view.layout.y_of(p, y.unwrap_or(0.0) as f64)))
    }

    /// The section being read, by Proof's rule (Sources/Proof/Reader.swift).
    fn section(&self) -> Option<usize> {
        let v = &self.view;
        let p = v.layout.page_at(v.offset);
        let k = v.layout.scales[p] as f64;
        let at_end = v.offset >= v.max_offset();
        let line = if at_end { v.offset + v.view_h() - (24.0 * k) as i64 } else { v.offset + (60.0 * k) as i64 };
        let mut best = None;
        for i in 0..self.outline.entries.len() {
            if let Some((_, y)) = self.entry_y(i) {
                if y <= line { best = Some(i) } else if best.is_some() { break }
            }
        }
        best.or(if self.outline.entries.is_empty() { None } else { Some(0) })
    }

    pub(super) fn toggle_outline(&mut self) {
        if self.view.outline_open {
            self.view.outline_open = false;
            self.focus = Focus::Page;
        } else {
            if self.outline.entries.is_empty() { return self.say("No outline"); }
            self.view.outline_open = true;
            self.focus = Focus::Outline;
            if let Some(s) = self.section() { self.outline.chosen = s; }
            log(&format!("outline: {}", self.outline.entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>().join(" | ")));
        }
        self.reframe();
    }

    pub(super) fn go_section(&mut self, i: usize) {
        self.focus = Focus::Page;
        let Some((p, y)) = self.entry_y(i) else { return self.draw() };
        log(&format!("section {} → page {}", self.outline.entries[i].title, p + 1));
        let room = (HEADING_ROOM * self.view.layout.scales[p] as f64) as i64;
        self.jump_to(y - room);
    }

    /// [[ and ]]: the previous or next section's heading at the view's top, a jump (vim's section motions).
    pub(super) fn section_step(&mut self, dir: i64) {
        let tops: Vec<i64> = (0..self.outline.entries.len())
            .filter_map(|i| self.entry_y(i).map(|(p, y)| self.view.clamped(y - (HEADING_ROOM * self.view.layout.scales[p] as f64) as i64)))
            .collect();
        let offset = self.view.offset;
        let to = if dir > 0 { tops.iter().copied().filter(|&t| t > offset + 1).min() } else { tops.iter().copied().filter(|&t| t < offset - 1).max() };
        let Some(t) = to else { return };
        log(&format!("{} → page {}", if dir > 0 { "]]" } else { "[[" }, self.view.layout.page_at(t) + 1));
        self.jump_to(t);
    }

    pub(super) fn outline_key(&mut self, k: K) {
        let rows = self.outline_rows();
        if rows.is_empty() { self.focus = Focus::Page; return self.draw(); }
        let at = rows.iter().position(|&r| r == self.outline.chosen).unwrap_or(0);
        let i = self.outline.chosen;
        match k {
            K::Char('j') | K::Down => self.outline.chosen = rows[(at + 1).min(rows.len() - 1)],
            K::Char('k') | K::Up => self.outline.chosen = rows[at.saturating_sub(1)],
            K::Char('l') | K::Right => { self.outline.folded.remove(&i); }
            K::Char('h') | K::Left => {
                if self.has_children(i) && !self.outline.folded.contains(&i) { self.outline.folded.insert(i); }
                else if let Some(p) = self.parent(i) { self.outline.chosen = p; }
            }
            K::Enter => return self.go_section(i),
            K::Esc => self.focus = Focus::Page,
            K::Char('t') => return self.toggle_outline(),
            K::Char('q') | K::Ctrl('c') => self.quit = true,
            _ => {}
        }
        self.draw();
    }

    pub(super) fn draw_outline(&mut self, out: &mut Vec<u8>) {
        if !self.view.outline_open || self.outline.entries.is_empty() { return; }
        if self.focus != Focus::Outline {
            if let Some(s) = self.section() { self.outline.chosen = s; }
        }
        let rows = self.outline_rows();
        while !rows.contains(&self.outline.chosen) {
            match self.parent(self.outline.chosen) { Some(p) => self.outline.chosen = p, None => break }
        }
        let height = (self.view.size.rows as usize).saturating_sub(1);
        let at = rows.iter().position(|&r| r == self.outline.chosen).unwrap_or(0);
        if at < self.outline.top { self.outline.top = at; }
        if at >= self.outline.top + height { self.outline.top = at + 1 - height; }
        self.outline.top = self.outline.top.min(rows.len().saturating_sub(height));
        let w = (self.view.outline_w() - 1) as usize;
        let mut s = String::new();
        for r in 0..height {
            s += &format!("\x1b[{};1H", r + 1);
            match rows.get(self.outline.top + r) {
                Some(&i) => {
                    let e = &self.outline.entries[i];
                    let mark = if !self.has_children(i) { "  " } else if self.outline.folded.contains(&i) { "▸ " } else { "▾ " };
                    let text = fit(&format!(" {}{}{}", "  ".repeat(e.level), mark, e.title), w);
                    let (cf, cb) = (self.look.chosen_fg.at(self.night), self.look.chosen_bg.at(self.night));
                    let style = if i != self.outline.chosen {
                        String::new()
                    } else if self.focus != Focus::Outline {
                        "\x1b[1m".into()
                    } else if cf == Colour::Default && cb == Colour::Default {
                        "\x1b[7m".into()
                    } else {
                        format!("\x1b[1m{}", sgr(cf, cb))
                    };
                    s += &format!("{style}{text}\x1b[0m");
                }
                None => s += &" ".repeat(w),
            }
            s += "\x1b[2m│\x1b[0m";
        }
        if self.outline.drawn.as_deref() != Some(&s) {
            out.extend_from_slice(s.as_bytes());
            self.outline.drawn = Some(s);
        }
    }
}
