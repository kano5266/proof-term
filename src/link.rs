//! The links to the editor. Forward: vimtex starts `proof-term sync` for every view, so that command is a client that
//! hands the request to the reader over a socket. Inverse: `VimtexInverseSearch` in a headless Neovim finds the Neovim
//! that has the file open, as Proof does (Sources/Proof/SyncTeX.swift).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use crate::Msg;

/// Quoted for the shell tmux runs a command with.
fn sh_quote(s: &str) -> String { format!("'{}'", s.replace('\'', "'\\''")) }

/// Sockets go in $XDG_RUNTIME_DIR where there is one (Linux), else the user's temporary folder.
fn socket_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()).unwrap_or_else(std::env::temp_dir)
}

pub fn socket(pdf: &Path) -> PathBuf {
    let mut h: u64 = 0xcbf29ce484222325; // FNV-1a: std's hasher is not stable across Rust versions
    for b in pdf.to_string_lossy().bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    socket_dir().join(format!("proof-term-{h:016x}.sock"))
}

/// The reader's side of the socket; Err when another reader has the PDF.
pub fn listen(pdf: &Path, tx: Sender<Msg>) -> Result<PathBuf, String> {
    let path = socket(pdf);
    if path.exists() {
        let t0 = Instant::now();
        while UnixStream::connect(&path).is_ok() {
            if t0.elapsed() > Duration::from_secs(1) {
                return Err(format!("{} is already open in another proof-term", pdf.display()));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = std::fs::remove_file(&path);
    }
    let listener = UnixListener::bind(&path).map_err(|e| format!("cannot listen at {}: {e}", path.display()))?;
    std::thread::spawn(move || {
        for conn in listener.incoming().flatten() {
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2))); // a client that never writes must not block others
            let mut line = String::new();
            if BufReader::new(conn).read_line(&mut line).is_err() {
                continue;
            }
            let f: Vec<&str> = line.trim_end_matches('\n').split('\t').collect();
            if f.len() >= 3 && f[0] == "sync" {
                if let Ok(n) = f[1].parse() {
                    let pane = f.get(3).filter(|p| !p.is_empty()).map(|p| p.to_string());
                    if tx.send(Msg::Sync { line: n, tex: f[2].to_string(), pane }).is_err() {
                        break;
                    }
                }
            }
        }
    });
    Ok(path)
}

/// The client's side: `proof-term sync <pdf> <line> <tex>`.
pub fn sync(pdf: &Path, line: usize, tex: &Path) -> Result<(), String> {
    let pane = std::env::var("TMUX_PANE").unwrap_or_default();
    let msg = format!("sync\t{line}\t{}\t{pane}\n", tex.display());
    let path = socket(pdf);
    let send = |path: &Path| -> bool { UnixStream::connect(path).and_then(|mut s| s.write_all(msg.as_bytes())).is_ok() };
    if send(&path) {
        return Ok(());
    }
    if std::env::var_os("TMUX").is_none() {
        return Err(format!("no proof-term has {} open: run `proof-term {}` in a terminal", pdf.display(), pdf.display()));
    }
    // -d: the editor's pane keeps the keys
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = pdf.parent().unwrap_or(Path::new("/"));
    let mut split = std::process::Command::new("tmux");
    split.args(["split-window", "-h", "-d"]);
    if !pane.is_empty() { split.args(["-t", &pane]); }
    let status = split
        .arg("-c")
        .arg(dir)
        .arg(format!("{} {}", sh_quote(&exe.to_string_lossy()), sh_quote(&pdf.to_string_lossy())))
        .status()
        .map_err(|e| format!("tmux: {e}"))?;
    if !status.success() {
        return Err("tmux could not open a split".into());
    }
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(100));
        if send(&path) {
            return Ok(());
        }
    }
    Err("the new proof-term did not answer".into())
}

/// Inverse search: vimtex's own call in a headless Neovim. `qa!` after it, so Neovim exits even when the command is
/// unknown (vimtex lazy-loaded or missing); Neovim then exits 0, and the failure shows only as an E number on stderr.
pub fn show_in_editor(file: PathBuf, line: usize, pane: Option<String>, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let quoted = file.to_string_lossy().replace('\'', "''");
        let mut path = std::env::var("PATH").unwrap_or_default();
        if cfg!(target_os = "macos") {
            path += ":/opt/homebrew/bin:/usr/local/bin"; // a reader started outside a login shell may lack Homebrew's
        }
        let child = std::process::Command::new("nvim")
            .args(["--headless", "-c", &format!("VimtexInverseSearch {line} '{quoted}'"), "-c", "qa!"])
            .env("PATH", path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let say = |s: String| { let _ = tx.send(Msg::Said(s)); };
        let Ok(mut child) = child else { return say("Neovim could not be started".into()) };
        let t0 = Instant::now();
        let done = loop {
            match child.try_wait() {
                Ok(Some(_)) => break true,
                Ok(None) if t0.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(50)),
                _ => break false,
            }
        };
        if !done {
            let _ = child.kill();
            let _ = child.wait();
            return say("Neovim did not answer".into());
        }
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() { let _ = std::io::Read::read_to_string(&mut e, &mut err); }
        let failed = err.lines().find(|l| l.starts_with('E') && l[1..].split(':').next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())));
        if let Some(l) = failed {
            return say(if l.contains("VimtexInverseSearch") { "Neovim has no VimtexInverseSearch: is vimtex loaded?".into() } else { format!("Neovim: {}", l.chars().take(80).collect::<String>()) });
        }
        if let Some(p) = pane {
            let _ = std::process::Command::new("tmux").args(["select-pane", "-t", &p]).status();
        }
    });
}
