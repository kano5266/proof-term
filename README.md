<h1 align="center">proof-term</h1>

<p align="center"><b>Made for Neovim. Made for LaTeX. Made for the terminal.</b><br>A PDF reader for papers, beside your editor.</p>

<p align="center"><img src="docs/images/read.gif" width="800" alt="proof-term typed in the shell and the PDF shown in the terminal as a real page; + zooms in and the text stays sharp; d scrolls down, gliding."></p>

proof-term shows your PDF in the terminal as real pages, not as characters. It reads the file again on every LaTeX build and keeps your place. SyncTeX links the page and your source in both directions. It runs on macOS and Linux, inside tmux, and over SSH on the machine where you build. It is the terminal sister of [Proof](https://github.com/kano5266/proof), a PDF reader for papers on the Mac.

- Pages drawn by MuPDF and shown as images with the Kitty graphics protocol, in Ghostty and kitty. The trackpad scrolls them by the pixel.
- SyncTeX both ways with vimtex. `:VimtexView` shows the cursor's line and marks it, and a click on the page takes Neovim to the source line.
- Vim keys: `j` `k`, `gg` `G`, counts, marks, the jump list, `/` and `?`, `[[` `]]`. Press `f` to follow any link by typing its label.
- Inside tmux it opens in a split beside Neovim and leaves the keys with Neovim. Over SSH it sends the pages inline.
- One binary of about 6 MB, with MuPDF and SyncTeX compiled in. Its settings are one file in Ghostty's format.

## Install

With [Homebrew](https://brew.sh), on macOS (Apple silicon) or Linux (x86_64):

```sh
brew install kano5266/proof/proof-term
```

Or download a binary from the [latest release](https://github.com/kano5266/proof-term/releases/latest): macOS on Apple silicon, signed and notarized, or Linux on x86_64 with glibc 2.28 or later.

To build from source instead, with Rust 1.85 or later:

```sh
git clone https://github.com/kano5266/proof-term
cd proof-term
cargo install --path .     # proof-term in ~/.cargo/bin
```

The first build compiles MuPDF and takes a few minutes. It needs a C compiler, make, libclang and zlib's headers. On macOS the Command Line Tools have all of them. On Debian or Ubuntu, install `build-essential libclang-dev zlib1g-dev`. [Building](#building) has the rest, including a build without sudo. proof-term is built and tested on macOS and on Ubuntu 22.04.

You also need:

- a terminal with the Kitty graphics protocol, including Unicode placeholders and relative placements: Ghostty 1.4 or later, or kitty 0.31 or later. proof-term is tested in Ghostty 1.4 and kitty 0.51 on macOS. It also works in iTerm2's nightly build from 2026-12-04. iTerm2 3.7.9 and earlier, and any terminal without these, get a message at start.
- inside tmux, tmux 3.3 or later with `set -g allow-passthrough all` in tmux.conf.
- LaTeX built with SyncTeX, which `-synctex=1` turns on. vimtex's latexmk adds it.

```sh
proof-term paper.pdf                               # read it; q quits
proof-term sync paper.pdf 120 /path/to/paper.tex   # show line 120 of paper.tex, as vimtex does
proof-term --help                                  # the usage and the keys
```

## With Neovim and vimtex

<p align="center"><img src="docs/images/vim.gif" width="800" alt="In Neovim, \lv on a line opens proof-term in a tmux split beside it, the line marked; + zooms in; \lv shows a section's heading; a word of it is changed and written, and the new build is read in place."></p>

```lua
vim.g.vimtex_view_method = "general"
vim.g.vimtex_view_general_viewer = "proof-term"
vim.g.vimtex_view_general_options = "sync @pdf @line @tex"
```

`:VimtexView` shows the cursor's line in the PDF and marks it for a moment. The page moves only when the line is out of view. If no reader has that PDF open and Neovim runs inside tmux, proof-term opens in a split beside Neovim, and the keys stay with Neovim. A click on a page shows its line in Neovim through vimtex's `VimtexInverseSearch`, and the keys go back to Neovim's pane.

Build with SyncTeX: `-synctex=1`, which vimtex's latexmk adds. Inverse search needs vimtex loaded in that Neovim. A plugin manager that loads vimtex only for `.tex` files works once a `.tex` file is open. If vimtex is missing, the reader says so.

## Keys

<p align="center"><img src="docs/images/keys.gif" width="800" alt="f puts a label on every link and typing one follows it; Ctrl-o comes back; t opens the outline and a section is chosen; i turns the pages dark."></p>

| Key | What it does |
|---|---|
| `j`&nbsp;`k` | scroll a little |
| `h`&nbsp;`l` | scroll sideways, when zoomed in past the pane's width |
| `d`&nbsp;`u` | half a screen down, up |
| Space&nbsp;`b` | a screen down, up |
| `gg`&nbsp;`G` | the start, the end |
| `12G` | page 12, as `12gg` does |
| `+`&nbsp;`-` | zoom in, out. The zoom shows beside the page number. |
| `0`&nbsp;`z` | the pane's width, the whole page in view |
| `m`&nbsp;letter | set a mark here. Marks are kept with the file. |
| `'`&nbsp;letter | back to the mark |
| `''` | back to where the last jump left |
| `[[`&nbsp;`]]` | the previous, the next section's heading |
| `Ctrl-o` | back to where a jump left. A jump is `gg`, `G`, `12G`, a sync that moved the page, a match or a section. |
| `Ctrl-i` | forward again |
| `/`&nbsp;`?` | search forwards, backwards, as you type and in any case. Every match is marked, and the nearest one is shown. |
| `n`&nbsp;`N` | the next, the previous match. After `?`, `n` goes up, as in vim. |
| Esc | end the search |
| `t` | the outline beside the pages, from your sections. The section you are in stays chosen as you scroll. |
| `i` | dark pages, their colours keeping their hue |
| `f` | label each link in view: a `\ref`, a `\cite`, a URL. Type a label to follow its link, and `Ctrl-o` comes back. |
| a&nbsp;click | the line in Neovim |
| the&nbsp;trackpad | scroll, sideways too |
| `r` | read the file again |
| `Ctrl-l` | draw everything again |
| `q`&nbsp;`ZZ`&nbsp;`ZQ` | quit |

In the search line, Up and Down bring back earlier searches, and Ctrl-w deletes a word. Enter or Esc gives the keys back to the page and keeps the search.

In the outline, `j` and `k` move, `l` and `h` open and fold, and Enter or a click goes to the section. Esc goes back to the page, and `t` closes the outline.

While `f`'s labels show, Backspace deletes a letter, and Esc, a click or a scroll removes the labels. A web address opens in the browser, or is shown over SSH.

A count or a `g` typed and waiting shows at the bar's right, like vim's `showcmd`. A file opens where you left it, at its zoom. proof-term keeps the places of 300 files in `~/.local/state/proof-term/places`, or under `$XDG_STATE_HOME`.

## Settings

Settings live in `~/.config/proof-term/config` (or under `$XDG_CONFIG_HOME`), in Ghostty's format: one `key = value` per line, and a line starting with `#` is a comment. `proof-term --show-config` prints every key with its default and what it does, ready to copy into the file. Each key is also a flag, `--key=value`, which wins over the file.

- `scroll-rows`, `wheel-rows`: how far `j` `k` and a trackpad tick move.
- `page-gap`: the gap between pages.
- `dark-pages`: dark pages at start.
- `transfer`: how pages reach the terminal, `file`, `direct` over SSH, or `auto`.
- `pages = color16`: 16 levels of each colour and of grey, for a slow link. It sends about a quarter of the data on a page of photographs, and a quarter less on a page of text.
- The colours. Left alone, they are the terminal's own, so proof-term follows its theme. A colour is `#rrggbb`, a palette index 0 to 255, or `default`; `light:<colour>,dark:<colour>` gives one for each, as the terminal says it is.

```
bar-name-foreground = #ffffff
bar-name-background = #6f86dd
bar-message-background = light:#f4dc9c,dark:#ead070
```

proof-term mentions any line it doesn't understand, once, when it starts.

## Inside tmux and over SSH

proof-term needs tmux 3.3 or later, with `set -g allow-passthrough all` in tmux.conf. With an older tmux, images do not get through, and the reader says so. Pages are placed relative to a placeholder cell, so tmux moves, clips and hides them with the pane.

With `allow-passthrough on` instead of `all`, tmux drops the images of a pane that is out of view. On the same machine, the reader sets `all` for its own pane. Over SSH it cannot reach your tmux, so a rebuild while its window is hidden leaves the old page showing until Ctrl-l.

Each reader uses image ids of its own, so several can run side by side. A page under 1 MB goes to tmux in one piece. A larger page, such as a page of photographs in full colour, goes in parts. When two readers send at once over SSH, one reader's page can fall between the other's parts and leave it blank. `pages = color16` keeps such pages under 1 MB, and Ctrl-l draws the pages again.

Over SSH, pages go to the terminal inline, since the terminal cannot read a file on the other machine. `transfer = auto`, the default, does this whenever `SSH_CONNECTION` is set. On a slow link, `pages = color16` sends about a quarter of the data on a page of photographs.

## Building

Rust 1.85 or later, and what MuPDF's build needs: a C compiler and make, libclang for bindgen, and zlib's headers. Without sudo, libclang can come from pip (`pip install --user libclang`). Then point bindgen at it and at gcc's built-in headers:

```sh
export LIBCLANG_PATH=$(python3 -c 'import clang, os; print(os.path.join(os.path.dirname(clang.__file__), "native"))')
export BINDGEN_EXTRA_CLANG_ARGS="-I$(dirname $(gcc -print-file-name=include/stddef.h))"
cargo build --release   # target/release/proof-term
```

## Licence

proof-term is under the GNU Affero General Public License, version 3 or later, as MuPDF is: see [LICENSE](LICENSE). The name "proof-term" is not covered by it. TeX Live's SyncTeX parser in `synctex/` keeps its own permissive licence, at the head of `synctex_parser.c`. [NOTICE](NOTICE) has the details.
