// TeX Live's SyncTeX parser (synctex/README.md); zlib reads .synctex.gz.
fn main() {
    cc::Build::new()
        .file("synctex/synctex_parser.c")
        .file("synctex/synctex_parser_utils.c")
        .include("synctex")
        // glibc declares vasprintf, which the parser calls, only under _GNU_SOURCE, and GCC 14 refuses an undeclared call
        .define("_GNU_SOURCE", None)
        // keeps its printed warnings off the reader's screen (synctex/quiet.h)
        .flag("-include")
        .flag(format!("{}/synctex/quiet.h", env!("CARGO_MANIFEST_DIR")))
        .warnings(false)
        .flag_if_supported("-w")
        .compile("synctex");
    println!("cargo:rustc-link-lib=z");
    println!("cargo:rerun-if-changed=synctex");
}
