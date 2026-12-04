#!/bin/sh
# release/formula.sh <tag> [folder]: the Homebrew formula for a published release, Formula/proof-term.rb, written into
# the tap's clone (kano5266/homebrew-proof) or printed. Its checksums are read from the release's own files on GitHub
# (the macOS binary from release/mac.sh, the Linux one attached by the Linux binary workflow), so it names what was
# published. Binaries, not a build from source: a build would compile MuPDF on every install and need LLVM.
# PROOF_TERM_ASSETS=<folder> reads the archives from that folder instead, to try a formula before a release.
set -e
TAG="${1:?usage: release/formula.sh <tag> [tap folder]}"; V="${TAG#v}"; TAP="$2"
REPO=kano5266/proof-term; URL="https://github.com/$REPO/releases/download/$TAG"
MAC="proof-term-$V-aarch64-apple-darwin.tar.gz"; LINUX="proof-term-$V-x86_64-unknown-linux-gnu.tar.gz"
if [ -n "$PROOF_TERM_ASSETS" ]; then D="$PROOF_TERM_ASSETS"; URL="file://$D"
else D=$(mktemp -d); gh release download "$TAG" -R "$REPO" -p "$MAC" -p "$LINUX" -D "$D"; fi
sum() { shasum -a 256 "$D/$1" | awk '{print $1}'; }
FORMULA=$(cat <<RUBY
class ProofTerm < Formula
  desc "PDF reader for LaTeX in the terminal, with SyncTeX both ways"
  homepage "https://github.com/$REPO"
  license "AGPL-3.0-or-later"

  on_macos do
    depends_on arch: :arm64
    url "$URL/$MAC"
    sha256 "$(sum "$MAC")"
  end

  on_linux do
    depends_on arch: :x86_64
    url "$URL/$LINUX"
    sha256 "$(sum "$LINUX")"
  end

  def install
    bin.install "proof-term"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/proof-term --version")
  end
end
RUBY
)
if [ -n "$TAP" ]; then mkdir -p "$TAP/Formula"; printf '%s\n' "$FORMULA" > "$TAP/Formula/proof-term.rb"; echo "wrote $TAP/Formula/proof-term.rb"
else printf '%s\n' "$FORMULA"; fi
