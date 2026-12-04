//! proof-term's settings, read from `$XDG_CONFIG_HOME/proof-term/config` (~/.config by default) in Ghostty's format:
//! a `key = value` a line, a line beginning with `#` a comment. Every key is also a command-line flag, `--key=value`,
//! which wins over the file. KEYS is the one list of them: `--show-config` prints it.

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Colour {
    Default,
    Index(u8),
    Rgb(u8, u8, u8),
}

/// A colour by day and at night.
#[derive(Clone, Copy, Debug)]
pub struct Pair {
    light: Colour,
    dark: Colour,
}

impl Pair {
    const fn one(c: Colour) -> Pair { Pair { light: c, dark: c } }
    pub fn at(&self, night: bool) -> Colour { if night { self.dark } else { self.light } }
}

/// An image's colour, with its opacity, by day and at night.
#[derive(Clone, Copy, Debug)]
pub struct Rgba {
    light: [u8; 4],
    dark: [u8; 4],
}

impl Rgba {
    pub fn at(&self, night: bool) -> [u8; 4] { if night { self.dark } else { self.light } }
}

#[derive(Clone, Debug)]
pub struct Look {
    pub name_fg: Pair,
    pub name_bg: Pair,
    pub text: Pair,
    pub dim: Pair,
    pub message_fg: Pair,
    pub message_bg: Pair,
    pub cursor: Pair,
    pub chosen_fg: Pair,
    pub chosen_bg: Pair,
    pub label_fg: Pair,
    pub label_bg: Pair,
    pub mark: Rgba,
    pub current: Rgba,
}

/// Every setting: its name, its default as written in the file, and what it does.
pub const KEYS: &[(&str, &str, &str)] = &[
    ("scroll-rows", "3", "rows j, k, h and l move"),
    ("wheel-rows", "3", "rows one tick of the trackpad or wheel moves"),
    ("page-gap", "12", "pixels between pages"),
    ("dark-pages", "false", "start with dark pages (i turns them light and dark)"),
    ("transfer", "auto", "how pages reach the terminal: file (a temporary file, fastest), direct (inline, works over SSH), auto (direct over SSH)"),
    ("pages", "full", "full, or color16: 16 levels of each colour and of grey, for a slow link (less to send, coarser photographs and letter edges)"),
    ("bar-name-foreground", "default", "the file's name in the bar"),
    ("bar-name-background", "default", "behind the file's name"),
    ("bar-text", "default", "the page and a search in the bar"),
    ("bar-dim", "8", "the zoom and the keys typed so far"),
    ("bar-message-foreground", "3", "a message in the bar"),
    ("bar-message-background", "default", "behind a message"),
    ("prompt-cursor", "default", "the search line's cursor"),
    ("outline-chosen-foreground", "default", "the outline's chosen row while it has the keys (both default: reverse)"),
    ("outline-chosen-background", "default", "behind it"),
    ("label-foreground", "#1e1e1e", "f's labels"),
    ("label-background", "#ffd640", "behind them"),
    ("mark", "#ffd64073", "SyncTeX's marks and a search's matches, drawn on the page (#rrggbb or #rrggbbaa)"),
    ("match-current", "#408cff6e", "the match gone to (#rrggbb or #rrggbbaa)"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Transfer { Auto, File, Direct }

#[derive(Clone, Debug)]
pub struct Settings {
    pub scroll_rows: i64,
    pub wheel_rows: i64,
    pub page_gap: i64,
    pub dark_pages: bool,
    pub transfer: Transfer,
    pub color16: bool,
}

#[derive(Clone, Debug)]
pub struct Config {
    pub look: Look,
    pub settings: Settings,
}

impl Default for Config {
    fn default() -> Config {
        let none = Pair::one(Colour::Default);
        let clear = Rgba { light: [0; 4], dark: [0; 4] };
        let mut c = Config {
            look: Look { name_fg: none, name_bg: none, text: none, dim: none, message_fg: none, message_bg: none, cursor: none, chosen_fg: none, chosen_bg: none, label_fg: none, label_bg: none, mark: clear, current: clear },
            settings: Settings { scroll_rows: 3, wheel_rows: 3, page_gap: 12, dark_pages: false, transfer: Transfer::Auto, color16: false },
        };
        for (k, v, _) in KEYS {
            c.set(k, v);
        }
        c
    }
}

impl Config {
    /// One key set from its text; false when the key or the value is not understood.
    pub fn set(&mut self, k: &str, v: &str) -> bool {
        let pair = |v: &str| both(v, colour).map(|(light, dark)| Pair { light, dark });
        let rgba = |v: &str| both(v, |s| match hex(s)?[..] { [r, g, b] => Some([r, g, b, 115]), [r, g, b, a] => Some([r, g, b, a]), _ => None }).map(|(light, dark)| Rgba { light, dark });
        let number = |v: &str, lo: i64, hi: i64| v.parse::<i64>().ok().filter(|n| (lo..=hi).contains(n));
        let (l, st) = (&mut self.look, &mut self.settings);
        match k {
            "scroll-rows" => number(v, 1, 100).map(|n| st.scroll_rows = n),
            "wheel-rows" => number(v, 1, 20).map(|n| st.wheel_rows = n),
            "page-gap" => number(v, 0, 200).map(|n| st.page_gap = n),
            "dark-pages" => match v { "true" => Some(true), "false" => Some(false), _ => None }.map(|b| st.dark_pages = b),
            "pages" => match v { "full" => Some(false), "color16" => Some(true), _ => None }.map(|b| st.color16 = b),
            "transfer" => match v { "auto" => Some(Transfer::Auto), "file" => Some(Transfer::File), "direct" => Some(Transfer::Direct), _ => None }.map(|t| st.transfer = t),
            "bar-name-foreground" => pair(v).map(|p| l.name_fg = p),
            "bar-name-background" => pair(v).map(|p| l.name_bg = p),
            "bar-text" => pair(v).map(|p| l.text = p),
            "bar-dim" => pair(v).map(|p| l.dim = p),
            "bar-message-foreground" => pair(v).map(|p| l.message_fg = p),
            "bar-message-background" => pair(v).map(|p| l.message_bg = p),
            "prompt-cursor" => pair(v).map(|p| l.cursor = p),
            "outline-chosen-foreground" => pair(v).map(|p| l.chosen_fg = p),
            "outline-chosen-background" => pair(v).map(|p| l.chosen_bg = p),
            "label-foreground" => pair(v).map(|p| l.label_fg = p),
            "label-background" => pair(v).map(|p| l.label_bg = p),
            "mark" => rgba(v).map(|p| l.mark = p),
            "match-current" => rgba(v).map(|p| l.current = p),
            _ => None,
        }
        .is_some()
    }

    /// The settings file's text read into these settings; the lines not understood come back.
    pub fn read(&mut self, text: &str) -> Vec<String> {
        let mut bad = vec![];
        for (i, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') { continue; } // as Ghostty's: a comment is a whole line
            match line.split_once('=') {
                Some((k, v)) if self.set(k.trim(), v.trim()) => {}
                Some((k, _)) => bad.push(match choices(k.trim()) {
                    Some(c) => format!("line {} ({}: {c})", i + 1, k.trim()),
                    None => format!("line {} ({})", i + 1, k.trim()),
                }),
                None => bad.push(format!("line {}", i + 1)),
            }
        }
        bad
    }
}

/// The values a key with a fixed set of them takes, for a message.
pub fn choices(k: &str) -> Option<&'static str> {
    match k {
        "dark-pages" => Some("true or false"),
        "transfer" => Some("file, direct or auto"),
        "pages" => Some("full or color16"),
        _ => None,
    }
}

/// Every key with its default and what it does, as a settings file.
pub fn show() -> String {
    let mut s = format!("# proof-term's settings, with their defaults. The file: {}\n", path().map(|p| p.display().to_string()).unwrap_or_default());
    s += "# A colour is #rrggbb, a palette index 0 to 255, or default; light:<colour>,dark:<colour> gives one for each.\n";
    for (k, v, doc) in KEYS {
        s += &format!("\n# {doc}\n{k} = {v}\n");
    }
    s
}

pub fn sgr(fg: Colour, bg: Colour) -> String {
    let f = match fg { Colour::Default => "39".to_string(), Colour::Index(n) => format!("38;5;{n}"), Colour::Rgb(r, g, b) => format!("38;2;{r};{g};{b}") };
    let b = match bg { Colour::Default => "49".to_string(), Colour::Index(n) => format!("48;5;{n}"), Colour::Rgb(r, g, b) => format!("48;2;{r};{g};{b}") };
    format!("\x1b[{f};{b}m")
}

fn hex(s: &str) -> Option<Vec<u8>> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 && h.len() != 8 { return None; }
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).ok()).collect()
}

fn colour(s: &str) -> Option<Colour> {
    if s == "default" { return Some(Colour::Default); }
    if let Ok(n) = s.parse::<u8>() { return Some(Colour::Index(n)); }
    match hex(s)?[..] { [r, g, b] => Some(Colour::Rgb(r, g, b)), _ => None }
}

/// `x`, or `light:x,dark:y`, each read by `one`.
fn both<T: Copy>(v: &str, one: impl Fn(&str) -> Option<T>) -> Option<(T, T)> {
    if let Some(rest) = v.strip_prefix("light:") {
        let (l, d) = rest.split_once(",dark:")?;
        return Some((one(l.trim())?, one(d.trim())?));
    }
    let c = one(v)?;
    Some((c, c))
}

pub fn path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("proof-term").join("config"))
}

/// The settings file read, and its lines not understood.
pub fn load() -> (Config, Vec<String>) {
    let mut c = Config::default();
    let bad = path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| c.read(&t)).unwrap_or_default();
    (c, bad)
}

/// What the terminal said at start: whether it is at night (None: it did not say), and whether it showed a Kitty
/// image (None: not asked, inside tmux).
pub struct Terminal {
    pub night: Option<bool>,
    pub kitty: Option<bool>,
}

/// Asks the terminal, before the keys are read: whether it is at night (CSI ? 996 n), outside tmux whether it takes
/// Kitty graphics (a=q), and last the device attributes (CSI c), which every terminal answers and in order. Reading up
/// to that answer leaves no late reply for the key reader: crossterm would take one for the start of a key and hold
/// every key after it. Inside tmux, tmux answers the first and the last itself.
pub fn ask_terminal(tmux: bool) -> Terminal {
    use std::io::Write;
    let mut o = std::io::stdout();
    let kitty_query = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\";
    let _ = write!(o, "{}\x1b[?996n\x1b[c", if tmux { "" } else { kitty_query });
    let _ = o.flush();
    let mut got = Vec::new();
    let t0 = std::time::Instant::now();
    let mut answered = false;
    while t0.elapsed() < std::time::Duration::from_secs(2) {
        let mut p = libc::pollfd { fd: 0, events: libc::POLLIN, revents: 0 };
        if unsafe { libc::poll(&mut p, 1, 50) } > 0 {
            let mut buf = [0u8; 256];
            let n = unsafe { libc::read(0, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
            if n > 0 { got.extend_from_slice(&buf[..n as usize]); }
            if has_attributes(&String::from_utf8_lossy(&got)) {
                answered = true;
                break;
            }
        }
    }
    let s = String::from_utf8_lossy(&got);
    let night = if s.contains("\x1b[?997;1n") { Some(true) } else if s.contains("\x1b[?997;2n") { Some(false) } else { None };
    let kitty = if tmux || !answered { None } else { Some(s.contains("\x1b_Gi=31;OK")) };
    Terminal { night, kitty }
}

/// The device attributes' answer, CSI ? <digits and ;> c, anywhere among the replies.
fn has_attributes(s: &str) -> bool {
    s.match_indices("\x1b[?").any(|(i, _)| {
        let rest = &s[i + 3..];
        let n = rest.bytes().take_while(|b| b.is_ascii_digit() || *b == b';').count();
        n > 0 && rest.as_bytes().get(n) == Some(&b'c')
    })
}

/// The Mac's appearance, asked of `defaults` with a 1 s limit: a stuck `defaults` must not hold the reader's start.
pub fn mac_night() -> bool {
    if !cfg!(target_os = "macos") { return false; }
    use std::process::{Command, Stdio};
    let Ok(mut child) = Command::new("defaults").args(["read", "-g", "AppleInterfaceStyle"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return false };
    let t0 = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if t0.elapsed() < std::time::Duration::from_secs(1) => std::thread::sleep(std::time::Duration::from_millis(10)),
            _ => { let _ = child.kill(); let _ = child.wait(); return false; }
        }
    }
    let mut out = String::new();
    if let Some(mut o) = child.stdout.take() { let _ = std::io::Read::read_to_string(&mut o, &mut out); }
    out.trim() == "Dark"
}
