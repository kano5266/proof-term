//! proof-term: a PDF reader for LaTeX in the terminal, after Proof (github.com/kano5266/proof). Pages are MuPDF's, shown by
//! the Kitty graphics protocol (Ghostty, kitty), inside tmux too.
//!
//! For vimtex: g:vimtex_view_method = 'general', g:vimtex_view_general_viewer = 'proof-term',
//! g:vimtex_view_general_options = 'sync @pdf @line @tex'.

mod app;
mod cli;
mod config;
mod geom;
mod kitty;
mod layout;
mod link;
mod render;
mod synctex;

use std::{io::Write, path::Path, sync::mpsc, time::Duration};

use cli::{fail, Command};
use crossterm::{event::Event, terminal};
use notify::{RecursiveMode, Watcher};

pub enum Msg {
    Input(Event),
    FileChanged,
    Render(render::Resp),
    Sync { line: usize, tex: String, pane: Option<String> },
    Said(String),
    Night(bool),
}

static STOP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A stop signal came: SIGHUP, SIGTERM or SIGINT.
pub fn stopped() -> bool { STOP.load(std::sync::atomic::Ordering::Relaxed) }

extern "C" fn on_signal(_: libc::c_int) { STOP.store(true, std::sync::atomic::Ordering::Relaxed); }

/// Appends a line to the file PROOF_TERM_LOG names, if set.
pub fn log(s: &str) {
    let Ok(path) = std::env::var("PROOF_TERM_LOG") else { return };
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64() % 1000.0;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{t:.3} {s}");
    }
}

// the alternate screen, the cursor hidden, mouse presses and the wheel reported (SGR)
const ENTER: &[u8] = b"\x1b[?1049h\x1b[?25l\x1b[2J\x1b[?1000h\x1b[?1006h";
const LEAVE: &[u8] = b"\x1b[?2026l\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l";

/// What the compiled-in parser answers for a line, as `synctex view` does.
fn check_view(pdf: &Path, line: usize, tex: &Path) {
    let boxes = synctex::forward(pdf, &tex.to_string_lossy(), line);
    for b in &boxes { println!("box page {} x {:.2} y {:.2} w {:.2} h {:.2}", b.page, b.rect.x, b.rect.y, b.rect.w, b.rect.h); }
    if let Some((page, rects)) = synctex::pick(&boxes, |_| Some((612.0, 792.0))) {
        println!("pick page {page}: {}", rects.iter().map(|r| format!("{:.1},{:.1} {:.1}x{:.1}", r.x, r.y, r.w, r.h)).collect::<Vec<_>>().join("; "));
    }
}

/// What the compiled-in parser answers for a point, as `synctex edit` does.
fn check_edit(pdf: &Path, page: usize, x: f64, y: f64) {
    match synctex::backward(pdf, page, x, y) {
        Some((f, l)) => println!("{}:{l}", f.display()),
        None => println!("none"),
    }
}

/// tmux passes graphics on only from 3.3, which added allow-passthrough; an unknown version is given the benefit.
fn tmux_passes_images() -> bool {
    let Ok(o) = std::process::Command::new("tmux").arg("-V").output() else { return true };
    let v = String::from_utf8_lossy(&o.stdout);
    let digits: String = v.split_whitespace().nth(1).unwrap_or("").chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut n = digits.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
    match (n.next(), n.next()) {
        (Some(major), Some(minor)) => (major, minor) >= (3, 3),
        _ => true, // master builds say "tmux next-3.6" and the like
    }
}

/// The terminal the pages are drawn in and its version, as far as they can be told. Inside tmux TERM_PROGRAM names tmux,
/// and LC_TERMINAL is the one the server started from, so there it is what the attached terminal answered tmux's
/// XTVERSION (client_termtype, tmux 3.3). Outside, LC_TERMINAL is set by iTerm2 and comes over SSH with LC_* (macOS
/// ssh_config).
fn terminal(tmux_here: bool, tmux: bool) -> (String, String) {
    if tmux_here {
        let Ok(o) = std::process::Command::new("tmux").args(["display-message", "-p", "#{client_termtype}"]).output() else { return Default::default() };
        let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
        let (name, version) = t.split_once(' ').unwrap_or((&t, ""));
        return (name.to_string(), version.to_string());
    }
    if tmux {
        return Default::default();
    }
    let var = |k| std::env::var(k).ok().filter(|v: &String| !v.is_empty());
    match var("TERM_PROGRAM") {
        Some(name) => (name, var("TERM_PROGRAM_VERSION").unwrap_or_default()),
        None => (var("LC_TERMINAL").unwrap_or_default(), var("LC_TERMINAL_VERSION").unwrap_or_default()),
    }
}

/// A version's leading numbers ("3.7.10beta1" is 3, 7, 10); none when it has none.
fn version_numbers(v: &str) -> Vec<u32> {
    v.split('.').map_while(|p| p.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()).collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (path, cfg, bad) = match cli::parse(&args) {
        Command::Read { path, cfg, bad } => (path, cfg, bad),
        Command::Sync { pdf, line, tex } => {
            if let Err(e) = link::sync(&pdf, line, &tex) {
                fail(&e);
            }
            return;
        }
        Command::CheckView { pdf, line, tex } => return check_view(&pdf, line, &tex),
        Command::CheckEdit { pdf, page, x, y } => return check_edit(&pdf, page, x, y),
        Command::ShowConfig => {
            print!("{}", config::show());
            return;
        }
        Command::Help => {
            print!("{}", cli::HELP);
            return;
        }
        Command::Version => {
            println!("proof-term {}", env!("CARGO_PKG_VERSION"));
            return;
        }
    };
    // tmux on this machine sets TMUX; one on the machine this SSH session comes from is told only by TERM, which SSH
    // passes on (tmux's own, or screen's in older setups): its graphics must be wrapped for passthrough just the same
    let tmux_here = std::env::var_os("TMUX").is_some();
    let term = std::env::var("TERM").unwrap_or_default();
    let tmux = tmux_here || term.starts_with("tmux") || term.starts_with("screen");
    let direct = match cfg.settings.transfer {
        config::Transfer::Auto => std::env::var_os("SSH_CONNECTION").is_some(),
        config::Transfer::File => false,
        config::Transfer::Direct => true,
    };
    let path = std::fs::canonicalize(&path).unwrap_or_else(|e| fail(&format!("{path}: {e}")));
    let Some(size) = app::Size::now().filter(|s| s.cell_w() > 0 && s.cell_h() > 0) else {
        fail("the terminal does not report its size in pixels")
    };

    let (tx, rx) = mpsc::channel::<Msg>();
    let req = render::spawn(path.clone(), tx.clone(), render::Output { tmux, color16: cfg.settings.color16 });
    let _ = req.send(render::Req::Open { build_no: 0 });
    let (sizes, outline) = match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Msg::Render(render::Resp::Opened { sizes, outline, .. })) => (sizes, outline),
        Ok(Msg::Render(render::Resp::OpenFailed { err, .. })) => fail(&format!("{}: {err}", path.display())),
        _ => fail("the PDF could not be opened"),
    };
    let socket = link::listen(&path, tx.clone()).unwrap_or_else(|e| fail(&e));
    log(&format!("start {} {} pages; terminal {}x{} cells, {}x{} px, cell {}x{}{}{}", path.display(), sizes.len(), size.cols, size.rows, size.xpx, size.ypx, size.cell_w(), size.cell_h(), if direct { ", direct" } else { "" }, if tmux { ", tmux" } else { "" }));

    // the folder, not the file: a build may delete the PDF and write it anew
    let name = path.file_name().map(|n| n.to_owned());
    let wtx = tx.clone();
    let mut watcher = notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
        if let Ok(e) = r {
            if !e.kind.is_access() && e.paths.iter().any(|p| p.file_name() == name.as_deref()) {
                let _ = wtx.send(Msg::FileChanged);
            }
        }
    })
    .unwrap_or_else(|e| fail(&format!("cannot watch the file: {e}")));
    watcher.watch(path.parent().unwrap(), RecursiveMode::NonRecursive).unwrap_or_else(|e| fail(&format!("cannot watch the folder: {e}")));

    if tmux_here && !tmux_passes_images() {
        fail("this tmux passes no images to the terminal: tmux 3.3 or later is needed (allow-passthrough)");
    }
    if tmux_here {
        // with `on`, tmux drops graphics sent while the pane is hidden (tmux(1), allow-passthrough), so a rebuild
        // then would leave the old pages showing; `all` for this pane alone
        if let Ok(pane) = std::env::var("TMUX_PANE") {
            let _ = std::process::Command::new("tmux").args(["set-option", "-p", "-t", &pane, "allow-passthrough", "all"]).status();
        }
    }
    for sig in [libc::SIGHUP, libc::SIGTERM, libc::SIGINT] {
        unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
    }
    terminal::enable_raw_mode().unwrap_or_else(|e| fail(&format!("raw mode: {e}")));
    let t_ask = std::time::Instant::now();
    let told = config::ask_terminal(tmux);
    log(&format!("asked the terminal in {} ms", t_ask.elapsed().as_millis()));
    // both answer the Kitty query, so their answer would pass. WezTerm has no Unicode placeholders
    // (wezterm-escape-parser's apc.rs); iTerm2 3.7.9 squeezes the pages and does not follow a moved relative placement,
    // and a later iTerm2, or one whose version cannot be told, is let through untried
    let (name, version) = terminal(tmux_here, tmux);
    let name = name.to_lowercase();
    let v = version_numbers(&version);
    let refused = if name.starts_with("wezterm") {
        Some("WezTerm does not show the images proof-term uses".to_string())
    } else if name.starts_with("iterm") && !v.is_empty() && v <= vec![3, 7, 9] {
        Some(format!("iTerm2 {version} does not show the images proof-term uses"))
    } else if told.kitty == Some(false) {
        Some("this terminal does not show Kitty graphics".to_string())
    } else {
        None
    };
    if let Some(who) = refused {
        let _ = terminal::disable_raw_mode();
        let _ = std::fs::remove_file(&socket);
        fail(&format!("{who}: use Ghostty (1.4 or later) or kitty (0.31 or later)"));
    }
    let leave = move || {
        let mut o = std::io::stdout().lock();
        let _ = o.write_all(LEAVE);
        let _ = o.flush();
        let _ = terminal::disable_raw_mode();
    };
    let sock = socket.clone();
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        leave();
        let _ = std::fs::remove_file(&sock);
        hook(info);
        std::process::exit(101); // a panic off the main thread would otherwise leave the reader running without it
    }));
    {
        let mut o = std::io::stdout().lock();
        let _ = o.write_all(ENTER);
        let _ = o.flush();
    }

    let local = std::env::var_os("SSH_CONNECTION").is_none();
    let night = told.night.unwrap_or_else(|| local && config::mac_night());
    if local && cfg!(target_os = "macos") {
        // Ghostty's light: and dark: themes follow the Mac's appearance
        let ntx = tx.clone();
        std::thread::spawn(move || {
            let mut was = config::mac_night();
            loop {
                std::thread::sleep(Duration::from_secs(15));
                let now = config::mac_night();
                if now != was && ntx.send(Msg::Night(now)).is_err() { break; }
                was = now;
            }
        });
    }
    if !bad.is_empty() {
        let _ = tx.send(Msg::Said(format!("Config not understood: {}", bad.join(", "))));
    }
    log(&format!("look: night {night} (terminal said {:?}), kitty {:?}, {} config lines not understood", told.night, told.kitty, bad.len()));

    let itx = tx.clone();
    std::thread::spawn(move || {
        while let Ok(e) = crossterm::event::read() {
            if itx.send(Msg::Input(e)).is_err() { break; }
        }
    });

    let mut app = app::App::new(path, sizes, outline, size, cfg, night, direct, tmux, req, tx, rx);
    app.run();
    leave();
    let _ = std::fs::remove_file(&socket);
}
