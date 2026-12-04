//! Kept between runs in $XDG_STATE_HOME/proof-term: the place and zoom each file was left at (`places`), and each
//! file's marks (`marks`), as vim keeps its marks in its shada file.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::Place;

const PLACES: usize = 300; // Proof's (Sources/Proof/Reader.swift)

fn state_file(name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("proof-term").join(name))
}

fn places_file() -> Option<PathBuf> { state_file("places") }

/// A file written through a temporary one: a crash mid-write must not lose what the others kept.
fn write_whole(f: &Path, text: &str) {
    if let Some(dir) = f.parent() { let _ = std::fs::create_dir_all(dir); }
    let tmp = f.with_extension("tmp");
    if std::fs::write(&tmp, text).is_ok() { let _ = std::fs::rename(&tmp, f); }
}

/// A file's marks: a line each, its path, the letter, then its place as written after a path in `places`.
pub(super) fn recall_marks(path: &Path) -> HashMap<char, Place> {
    let key = path.to_string_lossy();
    let Some(f) = state_file("marks") else { return HashMap::new() };
    std::fs::read_to_string(f).unwrap_or_default().lines().filter_map(|l| {
        let (p, rest) = l.split_once('\t')?;
        let (c, v) = rest.split_once('\t')?;
        let c = c.chars().next()?;
        (p == key).then(|| parse(&format!("{v}\t1")).map(|(at, _)| (c, at)))?
    }).collect()
}

pub(super) fn keep_marks(path: &Path, marks: &HashMap<char, Place>) {
    let Some(f) = state_file("marks") else { return };
    let key = path.to_string_lossy().to_string();
    let mut text: String = std::fs::read_to_string(&f).unwrap_or_default().lines().filter(|l| l.split('\t').next() != Some(key.as_str())).map(|l| format!("{l}\n")).collect();
    let mut letters: Vec<&char> = marks.keys().collect();
    letters.sort();
    for c in letters {
        let at = marks[c];
        text += &format!("{key}\t{c}\t{}\t{:.5}\t{:.5}\n", at.page, at.fx, at.fy);
    }
    write_whole(&f, &text);
}

fn read_places() -> Vec<(String, String)> {
    let Some(f) = places_file() else { return vec![] };
    std::fs::read_to_string(f).unwrap_or_default().lines().filter_map(|l| l.split_once('\t')).map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

pub(super) fn recall(path: &Path) -> Option<(Place, f64)> {
    let key = path.to_string_lossy();
    let (_, v) = read_places().into_iter().rev().find(|(p, _)| *p == key)?;
    parse(&v)
}

/// A file's place as written after its path: page, the two fractions, zoom.
fn format(at: Place, zoom: f64) -> String { format!("{}\t{:.5}\t{:.5}\t{}", at.page, at.fx, at.fy, zoom) }

fn parse(v: &str) -> Option<(Place, f64)> {
    let f: Vec<f64> = v.split('\t').filter_map(|x| x.parse().ok()).collect();
    let [page, fx, fy, zoom] = f[..] else { return None };
    Some((Place { page: page as usize, fx, fy }, zoom))
}

pub(super) fn keep_place(path: &Path, at: Place, zoom: f64) {
    let Some(f) = places_file() else { return };
    let key = path.to_string_lossy().to_string();
    let mut all: Vec<(String, String)> = read_places().into_iter().filter(|(p, _)| *p != key).collect();
    all.push((key, format(at, zoom)));
    let from = all.len().saturating_sub(PLACES);
    let text: String = all[from..].iter().map(|(p, v)| format!("{p}\t{v}\n")).collect();
    write_whole(&f, &text);
}
