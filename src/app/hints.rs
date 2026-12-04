//! Click with keyboard: f labels the links in view, and typing a label follows its link (mac/Frame/Hints.swift).

use std::io::Write;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, Focus};
use crate::{config::sgr, kitty::ANCHOR_ROW, log, render::{LinkTo, PageLink, Req, Resp}};

/// Vimium's letters, the home row first (mac/Frame/Hints.swift).
const ALPHABET: &str = "sadfjklewcmpgh";

/// Vimium's labels for n links (link_hints.js, hintStrings), as mac/Frame/Hints.swift's.
fn labels(n: usize) -> Vec<String> {
    if n == 0 { return vec![]; }
    let mut hints = vec![String::new()];
    let mut offset = 0;
    while hints.len() - offset < n || hints.len() == 1 {
        let h = hints[offset].clone();
        offset += 1;
        for c in ALPHABET.chars() { hints.push(format!("{c}{h}")); }
    }
    let mut out: Vec<String> = hints[offset..offset + n].to_vec();
    out.sort();
    out.into_iter().map(|l| l.chars().rev().collect()).collect()
}

/// Each link with its label and the label's cell; the cells drawn, to clear.
#[derive(Default)]
pub(super) struct Hints {
    links: Vec<(PageLink, String, (i64, i64))>,
    typed: String,
    drawn: Vec<(i64, i64, usize)>,
}

impl App {
    pub(super) fn start_hints(&mut self) {
        let v = self.view.view_rect();
        let pages: Vec<usize> = (self.view.layout.page_at(v.y0)..=self.view.layout.page_at(v.y1)).collect();
        let build_no = self.build_no;
        let _ = self.req.send(Req::Links { pages, build_no });
        let Some(Resp::Links { links, .. }) = self.wait(|r| matches!(r, Resp::Links { build_no: g, .. } if *g == build_no)) else { return };
        let ac = self.view.anchor_col();
        let mut shown: Vec<(PageLink, (i64, i64))> = vec![];
        for l in links {
            if let Some(at) = self.view.in_view(l.page, l.rect) {
                shown.push((l, (ANCHOR_ROW + at.row, ac + at.col)));
            }
        }
        if shown.is_empty() { return self.say("No links"); }
        let names = labels(shown.len());
        let cols = self.view.size.cols as i64;
        self.hints.links = shown
            .into_iter()
            .zip(names)
            .map(|((l, (row, mut col)), name)| {
                if row == ANCHOR_ROW && col <= ac { col = ac + 1; } // not over the anchor's cell: the pages hang from it
                col = col.min(cols - 1 - name.len() as i64);
                (l, name, (row, col))
            })
            .collect();
        self.hints.typed.clear();
        self.focus = Focus::Hints;
        log(&format!("hints: {} links: {}", self.hints.links.len(), self.hints.links.iter().map(|(l, n, (r, c))| format!("{n}@{r},{c}→{:?}", l.to)).collect::<Vec<_>>().join("; ")));
        self.draw();
    }

    /// The labels' keys; a letter no label begins with is ignored, as in Vimium.
    pub(super) fn hint_key(&mut self, e: KeyEvent) {
        match e.code {
            KeyCode::Esc => self.end_hints_for("Esc"),
            KeyCode::Char('c') if e.modifiers.contains(KeyModifiers::CONTROL) => self.end_hints_for("Ctrl-c"),
            KeyCode::Backspace => { self.hints.typed.pop(); self.draw(); }
            KeyCode::Char(c) => {
                let c = c.to_ascii_lowercase();
                if !ALPHABET.contains(c) { return; }
                let t = format!("{}{c}", self.hints.typed);
                if !self.hints.links.iter().any(|(_, n, _)| n.starts_with(&t)) { return; }
                if let Some(i) = self.hints.links.iter().position(|(_, n, _)| *n == t) {
                    let link = self.hints.links[i].0.clone();
                    self.end_hints_for("a label");
                    self.follow(link);
                } else {
                    self.hints.typed = t;
                    self.draw();
                }
            }
            _ => {}
        }
    }

    pub(super) fn end_hints_for(&mut self, why: &str) {
        log(&format!("hints: left by {why}"));
        self.hints.links.clear();
        self.hints.typed.clear();
        self.focus = Focus::Page;
        self.draw();
    }

    fn follow(&mut self, l: PageLink) {
        match l.to {
            LinkTo::Page(p, y) => {
                if p >= self.sizes.len() { return; }
                log(&format!("link → page {}, {:?}", p + 1, y));
                self.jump_to(self.view.layout.y_of(p, y.unwrap_or(0.0) as f64));
            }
            LinkTo::Web(uri) => {
                log(&format!("link → {uri}"));
                if self.direct { return self.say(uri); } // --direct (the default over SSH): the browser may be on the other machine
                let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
                let ok = std::process::Command::new(opener).arg(&uri).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().is_ok();
                if !ok { self.say(uri); }
            }
        }
    }

    pub(super) fn draw_hints(&mut self, out: &mut Vec<u8>) {
        let ac = self.view.anchor_col();
        for (row, col, len) in self.hints.drawn.drain(..) {
            for c in col..col + len as i64 {
                if row == ANCHOR_ROW && c == ac { continue; }
                let _ = write!(out, "\x1b[{};{}H ", row + 1, c + 1);
            }
        }
        if self.focus != Focus::Hints { return; }
        let colours = sgr(self.look.label_fg.at(self.night), self.look.label_bg.at(self.night));
        let (label, typed) = (format!("\x1b[0;1m{colours}"), format!("\x1b[0;2m{colours}"));
        let t = &self.hints.typed;
        for (_, name, (row, col)) in &self.hints.links {
            if !name.starts_with(t.as_str()) { continue; }
            let up = name.to_uppercase();
            let _ = write!(out, "\x1b[{};{}H{typed}{}{label}{}\x1b[0m", row + 1, col + 1, &up[..t.len()], &up[t.len()..]);
            self.hints.drawn.push((*row, *col, name.len()));
        }
    }
}
