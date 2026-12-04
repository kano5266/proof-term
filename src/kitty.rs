//! The Kitty graphics commands, written by hand: each asks for no reply (q=2) and, inside tmux, is wrapped for
//! passthrough. The pages hang from an anchor: a placeholder cell of a 1×1 transparent image's virtual placement,
//! which tmux moves, clips and hides as text. Each page and mark is placed relative to it.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use std::fmt::Write as _;
use std::io::Write as _;

pub const ANCHOR_ROW: i64 = 0;
// Below -1073741824 an image is drawn under cells that have a background colour, so tmux's popups and the labels show
// over the pages.
const UNDER_CELLS: i32 = -1_073_741_824;
pub const PAGE_Z: i32 = UNDER_CELLS - 10;
pub const MATCH_Z: i32 = UNDER_CELLS - 6;
pub const MARK_Z: i32 = UNDER_CELLS - 5;

fn apc(keys: &str, payload: &str) -> String { format!("\x1b_G{keys},q=2;{payload}\x1b\\") }

fn wrap(c: &str) -> String { format!("\x1bPtmux;{}\x1b\\", c.replace('\x1b', "\x1b\x1b")) }

/// One command, wrapped for tmux when inside it.
pub fn cmd(tmux: bool, keys: &str, payload: &str) -> String {
    let c = apc(keys, payload);
    if tmux { wrap(&c) } else { c }
}

/// tmux discards a sequence longer than its `input-buffer-size`, 1 MB by default; the doubled escapes count.
const PASS_MAX: usize = 1_000_000;

/// Synchronized output (?2026). Inside tmux it goes to the outer terminal alone, through passthrough: tmux passes
/// graphics on at once, so without it frames showed half their tiles moved (4 in 588, over 80 presses of j and k).
/// tmux itself is not told: when a pane's synchronized update ends, tmux 3.7 defers a redraw of the pane and drops
/// passthrough until it is done (its log: "adding %0 to deferred redraw"), which lost the first piece of a page
/// fetched just after a frame, over SSH.
pub fn frame(tmux: bool, start: bool) -> String {
    let s = if start { "\x1b[?2026h" } else { "\x1b[?2026l" };
    if tmux { format!("\x1bPtmux;\x1b{s}\x1b\\") } else { s.to_string() }
}

/// An image sent as a temporary file the terminal reads and deletes (t=t); its name must contain
/// "tty-graphics-protocol".
pub fn transmit_file(tmux: bool, id: u32, w: u32, h: u32, rgb_path: &std::path::Path) -> String {
    cmd(tmux, &format!("a=t,i={id},f=24,s={w},v={h},t=t"), &STANDARD.encode(rgb_path.to_string_lossy().as_bytes()))
}

/// Data sent inline (t=d) in the protocol's chunks of 4096 base64 characters. Inside tmux the chunks go in as few
/// passthrough sequences as tmux takes whole, one for most pages: tmux forwards a sequence in one piece, and between
/// sequences another pane's graphics can fall into a transfer, which the terminal then cannot finish (three readers
/// over SSH: 31 of 48 transfers cut into, one chunk a sequence).
fn chunked(tmux: bool, first_keys: &str, data: &[u8]) -> String {
    let all = STANDARD.encode(data);
    let mut out = String::new();
    let mut held = String::new(); // inside tmux: chunks not yet wrapped, already escaped
    let mut i = 0;
    loop {
        let j = (i + 4096).min(all.len());
        let more = (j < all.len()) as u8;
        let keys = if i == 0 { format!("{first_keys},m={more}") } else { format!("m={more}") };
        let c = apc(&keys, &all[i..j]);
        if tmux {
            let e = c.replace('\x1b', "\x1b\x1b");
            if !held.is_empty() && held.len() + e.len() > PASS_MAX {
                out += &format!("\x1bPtmux;{held}\x1b\\");
                held.clear();
            }
            held += &e;
        } else {
            out += &c;
        }
        if j == all.len() {
            break;
        }
        i = j;
    }
    if !held.is_empty() {
        out += &format!("\x1bPtmux;{held}\x1b\\");
    }
    out
}

pub fn transmit_png(tmux: bool, id: u32, png: &[u8]) -> String { chunked(tmux, &format!("a=t,i={id},f=100,t=d"), png) }

pub fn transmit_rgba_z(tmux: bool, id: u32, w: u32, h: u32, rgba: &[u8]) -> String {
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    let _ = z.write_all(rgba);
    let data = z.finish().unwrap_or_default();
    chunked(tmux, &format!("a=t,i={id},f=32,s={w},v={h},o=z,t=d"), &data)
}

/// The first 64 of Kitty's row and column diacritics (rowcolumn-diacritics.txt); a third one gives an id's top byte.
const DIACRITICS: [char; 64] = [
    '\u{305}', '\u{30D}', '\u{30E}', '\u{310}', '\u{312}', '\u{33D}', '\u{33E}', '\u{33F}', '\u{346}', '\u{34A}', '\u{34B}', '\u{34C}', '\u{350}', '\u{351}', '\u{352}', '\u{357}',
    '\u{35B}', '\u{363}', '\u{364}', '\u{365}', '\u{366}', '\u{367}', '\u{368}', '\u{369}', '\u{36A}', '\u{36B}', '\u{36C}', '\u{36D}', '\u{36E}', '\u{36F}', '\u{483}', '\u{484}',
    '\u{485}', '\u{486}', '\u{487}', '\u{592}', '\u{593}', '\u{594}', '\u{595}', '\u{597}', '\u{598}', '\u{599}', '\u{59C}', '\u{59D}', '\u{59E}', '\u{59F}', '\u{5A0}', '\u{5A1}',
    '\u{5A8}', '\u{5A9}', '\u{5AB}', '\u{5AC}', '\u{5AF}', '\u{5C4}', '\u{610}', '\u{611}', '\u{612}', '\u{613}', '\u{614}', '\u{615}', '\u{616}', '\u{617}', '\u{657}', '\u{658}',
];

/// An anchor id for `n`, of the form a placeholder carries in a 256-colour index: a 24-bit colour reaches the terminal
/// through tmux only when tmux knows the terminal takes one (its RGB feature), a 256-colour index always. The low byte
/// is the index, from 16, clear of the basic colours, which have codes of their own; the top byte is a diacritic.
pub fn anchor_id(n: u32) -> u32 {
    let low = 16 + n % 240;
    let top = 1 + (n / 240) % (DIACRITICS.len() as u32 - 1);
    top << 24 | low
}

/// Whether `id` has the anchor ids' form, which no other image may take.
pub fn anchor_form(id: u32) -> bool { id & 0x00FF_FF00 == 0 }

/// The anchor, image `id` (from `anchor_id`): its image, its virtual placement and its placeholder cell at `col`.
pub fn anchor(tmux: bool, col: i64, id: u32) -> String {
    let mut s = String::new();
    s += &cmd(tmux, &format!("a=t,i={id},f=32,s=1,v=1,t=d"), &STANDARD.encode([0u8, 0, 0, 0]));
    s += &anchor_placement(tmux, id);
    // Kitty's placeholder U+10EEEE, row and column 0 (diacritic U+0305), the id's top byte as a third diacritic
    let (low, top) = (id & 255, DIACRITICS[(id >> 24) as usize % DIACRITICS.len()]);
    let _ = write!(s, "\x1b[{};{}H\x1b[38;5;{low}m\u{10EEEE}\u{0305}\u{0305}{top}\x1b[39m", ANCHOR_ROW + 1, col + 1);
    s
}

/// Sent every frame, so the anchor survives a clear. It has no placement id: that would ride on the underline colour,
/// which tmux passes only to a terminal it knows takes one.
pub fn anchor_placement(tmux: bool, id: u32) -> String { cmd(tmux, &format!("a=p,U=1,i={id},c=1,r=1"), "") }

/// A placement of image `id` relative to the anchor image `parent`, cropped to the source rectangle.
#[allow(clippy::too_many_arguments)]
pub fn child(tmux: bool, parent: u32, id: u32, pid: u32, rows: i64, y_off: i64, cols: i64, x_off: i64, src_x: i64, src_y: i64, w: i64, h: i64, z: i32) -> String {
    cmd(tmux, &format!("a=p,i={id},p={pid},P={parent},H={cols},V={rows},X={x_off},Y={y_off},x={src_x},y={src_y},w={w},h={h},z={z},C=1"), "")
}

pub fn hide(tmux: bool, id: u32) -> String { cmd(tmux, &format!("a=d,d=i,i={id},p=1"), "") }

pub fn hide_all(tmux: bool, id: u32) -> String { cmd(tmux, &format!("a=d,d=i,i={id}"), "") }

pub fn free(tmux: bool, id: u32) -> String { cmd(tmux, &format!("a=d,d=I,i={id}"), "") }
