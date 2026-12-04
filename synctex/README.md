# SyncTeX's parser

TeX Live's own SyncTeX parser, by Jérôme Laurens, version 1.21, copied unchanged from Proof (`Sources/SyncTeX/` in github.com/kano5266/proof), which copied it from TeX Live's source (`texk/web2c/synctexdir` in github.com/TeX-Live/texlive-source, fetched 2026-12-03). proof-term compiles it in (`build.rs`) and calls it from `src/synctex.rs`, so SyncTeX works with no `synctex` command installed. Its licence is the one at the head of `synctex_parser.c`: free to use, copy and modify, its notice kept.

`quiet.h` is proof-term's, not TeX Live's: build.rs includes it before the parser's sources, so the warnings the parser prints (`SyncTeX Warning: No tag for …`) do not land on the screen the reader draws. The parser's files are left as TeX Live has them.
