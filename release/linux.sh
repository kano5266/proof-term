#!/bin/sh
# release/linux.sh <version>: the Linux release binary, built inside quay.io/pypa/manylinux_2_28_x86_64 with the crate
# mounted at the working directory. That image's glibc is 2.28, and a binary built against it runs on any later one
# (Ubuntu 20.04 on, Debian 10 on, RHEL 8 on); clang comes from its own packages, for bindgen to read MuPDF's headers.
# Writes proof-term-<version>-x86_64-unknown-linux-gnu.tar.gz: the binary, README.md, LICENSE and NOTICE.
set -e
V="${1:?usage: release/linux.sh <version>}"
dnf install -y -q clang-devel zlib-devel >/dev/null
[ -x "$HOME/.cargo/bin/cargo" ] || curl -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal
. "$HOME/.cargo/env"
cargo build --release --locked
NAME="proof-term-$V-x86_64-unknown-linux-gnu"
rm -rf "dist/$NAME"; mkdir -p "dist/$NAME"
cp target/release/proof-term README.md LICENSE NOTICE "dist/$NAME/"
strip "dist/$NAME/proof-term"
tar -czf "dist/$NAME.tar.gz" -C dist "$NAME"
# the newest glibc symbol the binary asks for: 2.28 at most, or it will not run where promised
objdump -T "dist/$NAME/proof-term" | grep -o 'GLIBC_[0-9.]*' | sort -uV | tail -1
ls -l "dist/$NAME.tar.gz"
