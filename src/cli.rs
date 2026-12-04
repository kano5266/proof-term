//! The command line: what proof-term is asked to do, and its usage and help.

use std::path::PathBuf;

use crate::config::{self, Config};

const USAGE: &str = "usage: proof-term [--key=value ...] <pdf>   (proof-term --help for more)";

pub const HELP: &str = "proof-term: a PDF reader for LaTeX in the terminal, with SyncTeX both ways for Neovim and vimtex.
Pages are shown with the Kitty graphics protocol (Ghostty 1.4 or later, kitty 0.31 or later), inside tmux too.

usage:
  proof-term [--key=value ...] <pdf>    read a PDF
  proof-term sync <pdf> <line> <tex>    show <line> of <tex> in the reader that has <pdf> (what vimtex runs);
                                        inside tmux, with no reader open, one opens in a split
  proof-term --show-config              every setting with its default, as a settings file
  proof-term --help | --version

settings: ~/.config/proof-term/config (or $XDG_CONFIG_HOME), a `key = value` a line. Each key is also a flag,
  --key=value or --key value, which wins over the file; --dark-pages alone turns it on; --direct is --transfer=direct.

vimtex:
  vim.g.vimtex_view_method = \"general\"
  vim.g.vimtex_view_general_viewer = \"proof-term\"
  vim.g.vimtex_view_general_options = \"sync @pdf @line @tex\"
  tmux needs `set -g allow-passthrough all`.

keys:
  j k, h l          down and up, left and right       d u, Space b    half a screen, a screen
  gg G, 12G         the start, the end, page 12       Ctrl-o Ctrl-i   back and forward along jumps
  + - 0 z           zoom in, out, the width, the whole page
  / ? n N, Esc      search forwards, backwards; next, previous; end it
  m a, 'a, ''       set mark a, back to it, back to where the last jump left
  [[ ]]             the previous, the next section    t               the outline
  f                 follow a link by its label        i               dark pages
  a click           its source line in Neovim         r, Ctrl-l       read the file again, draw again
  q, ZZ, ZQ         quit
";

pub enum Command {
    /// Read a PDF (the path as given) with the settings; `bad` holds the settings file's lines not understood.
    Read { path: String, cfg: Config, bad: Vec<String> },
    Sync { pdf: PathBuf, line: usize, tex: PathBuf },
    /// The parser's answers, to compare with `synctex view` and `synctex edit`.
    CheckView { pdf: PathBuf, line: usize, tex: PathBuf },
    CheckEdit { pdf: PathBuf, page: usize, x: f64, y: f64 },
    ShowConfig,
    Help,
    Version,
}

pub fn fail(s: &str) -> ! {
    eprintln!("proof-term: {s}");
    std::process::exit(1)
}

fn absolute(p: &str) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| std::env::current_dir().map(|d| d.join(p)).unwrap_or_else(|_| PathBuf::from(p)))
}

/// The arguments, the program's name left out, as a command; a usage error ends the process.
pub fn parse(args: &[String]) -> Command {
    match args.first().map(String::as_str) {
        Some("sync") => {
            let [_, pdf, line, tex] = args else { fail(USAGE) };
            let line: usize = line.parse().unwrap_or_else(|_| fail(USAGE));
            return Command::Sync { pdf: absolute(pdf), line, tex: absolute(tex) };
        }
        Some("check-view") => {
            let [_, pdf, line, tex] = args else { fail("check-view <pdf> <line> <tex>") };
            return Command::CheckView { pdf: absolute(pdf), line: line.parse().unwrap_or(0), tex: absolute(tex) };
        }
        Some("check-edit") => {
            let [_, pdf, page, x, y] = args else { fail("check-edit <pdf> <page> <x> <y>") };
            return Command::CheckEdit { pdf: absolute(pdf), page: page.parse().unwrap_or(1), x: x.parse().unwrap_or(0.0), y: y.parse().unwrap_or(0.0) };
        }
        _ => {}
    }
    let (mut cfg, bad) = config::load();
    let mut path = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "-h" | "--help" => return Command::Help,
            "-V" | "--version" => return Command::Version,
            "--show-config" => return Command::ShowConfig,
            "--direct" => { cfg.set("transfer", "direct"); }
            f if f.starts_with("--") => {
                let f = &f[2..];
                let key = f.split('=').next().unwrap_or("");
                if !config::KEYS.iter().any(|(k, _, _)| *k == key) {
                    fail(&format!("--{key}: not an option (proof-term --help, proof-term --show-config)"));
                }
                let (k, v) = match f.split_once('=') {
                    Some((k, v)) => (k.to_string(), v.to_string()),
                    None if f == "dark-pages" => (f.to_string(), "true".to_string()),
                    None => (f.to_string(), it.next().cloned().unwrap_or_else(|| fail(&format!("--{f} needs a value")))),
                };
                if !cfg.set(&k, &v) {
                    if let Some(c) = config::choices(&k) { fail(&format!("--{k} {v}: {k} is {c}")); }
                    fail(&format!("--{k} {v}: not a setting or not a value for it (proof-term --show-config lists them)"));
                }
            }
            f if f.starts_with('-') => fail(&format!("{f}: not an option\n{USAGE}")),
            _ if path.is_none() => path = Some(a.clone()),
            _ => fail(&format!("one PDF at a time: {a}")),
        }
    }
    let Some(path) = path else { fail(USAGE) };
    Command::Read { path, cfg, bad }
}
