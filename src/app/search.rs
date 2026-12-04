//! Search: / and its line, the matches found a few pages at a time, n and N.

use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{App, Focus};
use crate::{log, render::{Match, Req}};

#[derive(Default)]
pub(super) struct Search {
    pub(super) words: String,
    pub(super) no: u32,
    pub(super) matches: Vec<Match>,
    pub(super) on_page: HashMap<usize, Vec<usize>>,
    pub(super) at: Option<usize>,
    pub(super) seeking: bool,
    pub(super) went: bool,
    pub(super) sent: bool,   // the match images held by the terminal
    pub(super) placed: bool, // placements of them shown
    pub(super) backward: bool, // started with ?: n goes up and N down, as vim's
}

impl App {
    /// Starts a search; with `go`, the first match at or below the view's top is gone to once found.
    pub(super) fn find(&mut self, words: String, go: bool) {
        self.search.no += 1;
        self.search.words = words.clone();
        self.search.matches.clear();
        self.search.on_page.clear();
        self.search.at = None;
        self.search.seeking = !words.is_empty();
        self.search.went = !go;
        let _ = self.req.send(Req::Search { words, search_no: self.search.no });
    }

    pub(super) fn found(&mut self, matches: Vec<Match>, done: bool) {
        let from = self.search.matches.len();
        for m in matches {
            self.search.on_page.entry(m.page).or_default().push(self.search.matches.len());
            self.search.matches.push(m);
        }
        if done {
            self.search.seeking = false;
            log(&format!("search {:?}: {} matches", self.search.words, self.search.matches.len()));
        }
        if !self.search.went {
            let top = self.view.offset;
            let y = |app: &Self, i: usize| {
                let Match { page: p, rect: r } = app.search.matches[i];
                if p < app.view.layout.tops.len() { app.view.layout.y_of(p, r.y) } else { i64::MAX }
            };
            let n = self.search.matches.len();
            if !self.search.backward {
                // forward: the first match at or below the view's top
                if let Some(i) = (from..n).find(|&i| y(self, i) >= top) {
                    self.search.went = true;
                    return self.go_match(i);
                }
                if done && n > 0 {
                    self.search.went = true;
                    return self.go_match(0);
                }
            } else if done || (from..n).any(|i| y(self, i) >= top) {
                // backward: the last match above the view's top, known once a match past it has come; else the last
                self.search.went = true;
                if let Some(i) = (0..n).rev().find(|&i| y(self, i) < top) { return self.go_match(i); }
                if n > 0 { return self.go_match(n - 1); }
            }
        }
        self.draw();
    }

    fn go_match(&mut self, i: usize) {
        self.search.at = Some(i);
        let Match { page: p, rect } = self.search.matches[i];
        log(&format!("match {} of {} → page {}", i + 1, self.search.matches.len(), p + 1));
        if p < self.sizes.len() {
            self.reveal(p, rect, false);
        }
        self.show();
    }

    /// n and N, round the ends (Sources/Proof/Reader.swift's step); after ?, the other way round, as vim's.
    pub(super) fn step(&mut self, by: i64) {
        let by = if self.search.backward { -by } else { by };
        let n = self.search.matches.len() as i64;
        if n == 0 { return; }
        let at = match self.search.at { Some(a) => (a as i64 + by).rem_euclid(n), None => if by > 0 { 0 } else { n - 1 } };
        self.go_match(at as usize);
    }

    pub(super) fn end_search(&mut self) {
        if self.search.words.is_empty() { return; }
        self.find(String::new(), false);
        self.draw();
    }

    /// The search line, `/` forward or `?` backward.
    pub(super) fn open_prompt(&mut self, backward: bool) {
        self.search.backward = backward;
        self.focus = Focus::Prompt;
        self.typed.clear();
        self.recalled = None;
        self.draw();
    }

    /// The / line's keys, as vim's; Enter and Esc keep the search, as Proof's do.
    pub(super) fn prompt_key(&mut self, e: KeyEvent) {
        let ctrl = e.modifiers.contains(KeyModifiers::CONTROL);
        let before = self.typed.clone();
        match e.code {
            KeyCode::Enter | KeyCode::Esc => {
                self.focus = Focus::Page;
                let words = self.typed.trim().to_string();
                if !words.is_empty() {
                    self.history.retain(|w| *w != words);
                    self.history.push(words);
                }
            }
            KeyCode::Char('c') if ctrl => self.focus = Focus::Page,
            KeyCode::Char('u') if ctrl => self.typed.clear(),
            KeyCode::Char('w') if ctrl => self.typed = without_last_word(&self.typed),
            KeyCode::Backspace => {
                if self.typed.pop().is_none() {
                    self.focus = Focus::Page;
                    self.end_search();
                    return self.draw();
                }
            }
            KeyCode::Up | KeyCode::Down if !self.history.is_empty() => {
                let h = &self.history;
                self.recalled = match (self.recalled, e.code) {
                    (None, KeyCode::Up) => Some(h.len() - 1),
                    (Some(i), KeyCode::Up) => Some(i.saturating_sub(1)),
                    (Some(i), _) if i + 1 < h.len() => Some(i + 1),
                    _ => None,
                };
                self.typed = self.recalled.map(|i| h[i].clone()).unwrap_or_default();
            }
            KeyCode::Char(c) if !ctrl => self.typed.push(c),
            _ => {}
        }
        if self.typed != before && self.focus == Focus::Prompt {
            let w = self.typed.clone();
            self.find(w, true);
        }
        self.draw();
    }
}

/// Ctrl-w: the text up to and with the last separator before the last word, as vim's line does.
fn without_last_word(s: &str) -> String {
    let t = s.trim_end();
    let sep = |c: char| c.is_whitespace() || c.is_ascii_punctuation();
    let keep = t.char_indices().rev().find(|&(_, c)| sep(c)).map_or(0, |(i, c)| i + c.len_utf8());
    t[..keep].to_string()
}
