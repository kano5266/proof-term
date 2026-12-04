//! What the terminal holds of this reader: the image ids it may use, each page's or tile's image, what is placed,
//! what is asked of the render thread, and the commands to send with the next frame.

use std::collections::{HashMap, HashSet};

use crate::{kitty, render::Part};

/// Ids this process may use. Inside tmux every pane shares the outer terminal's ids, so two readers must not meet:
/// the anchor's id comes from the process id (`kitty::anchor_id`), and every other image takes one of a block of 1000
/// above 2^24 that only this process uses, never of the anchors' form.
pub(super) struct Ids {
    pub(super) anchor: u32,
    base: u32,
    next: u32,
    used: HashSet<u32>,
}

const BLOCK: u32 = 1000;

impl Ids {
    pub(super) fn new() -> Ids {
        let pid = std::process::id();
        let anchor = kitty::anchor_id(pid);
        let base = (1 << 24) + (pid % 4_000_000) * BLOCK;
        Ids { anchor, base, next: 0, used: HashSet::new() }
    }

    pub(super) fn take(&mut self) -> u32 {
        for k in 0..BLOCK {
            let n = (self.next + k) % BLOCK;
            if !kitty::anchor_form(self.base + n) && self.used.insert(self.base + n) {
                self.next = (n + 1) % BLOCK;
                return self.base + n;
            }
        }
        self.base + self.next // all in use: cannot happen while far images are freed
    }

    pub(super) fn give_back(&mut self, id: u32) { self.used.remove(&id); }

    pub(super) fn in_use(&self) -> impl Iterator<Item = &u32> { self.used.iter() }
}

pub(super) struct Held {
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) width: u32,
    pub(super) tiled: bool,
    pub(super) hash: [u8; 32],
    pub(super) build_no: u32,
}

#[derive(Default)]
pub(super) struct Images {
    pub(super) of: HashMap<Part, u32>,
    pub(super) held: HashMap<Part, Held>,
    pub(super) placed: HashSet<Part>,
    pub(super) pending: HashSet<Part>,
    pub(super) queued: String,
}

impl Images {
    /// The image id of a page or tile, given one if it has none.
    pub(super) fn id(&mut self, ids: &mut Ids, part: Part) -> u32 { *self.of.entry(part).or_insert_with(|| ids.take()) }

    /// A page or tile freed in the terminal with the next frame.
    pub(super) fn free(&mut self, ids: &mut Ids, tmux: bool, part: Part) {
        self.held.remove(&part);
        self.placed.remove(&part);
        self.pending.remove(&part);
        if let Some(id) = self.of.remove(&part) {
            self.queued += &kitty::free(tmux, id);
            ids.give_back(id);
        }
    }

    pub(super) fn free_all(&mut self, ids: &mut Ids, tmux: bool) {
        let parts: Vec<Part> = self.of.keys().copied().collect();
        for p in parts {
            self.free(ids, tmux, p);
        }
        self.pending.clear();
    }

    /// The terminal lost every image (a clear): nothing held, nothing placed; the ids stay for the same pages.
    pub(super) fn lost(&mut self) {
        self.held.clear();
        self.placed.clear();
        self.pending.clear();
    }
}
