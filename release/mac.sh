#!/bin/sh
# release/mac.sh <version>: the macOS release binary, for Apple silicon, from the crate at the working directory (the
# public tree, as Proof's release is built from Proof's): built for macOS 11 on, signed with this Mac's Developer ID
# Application certificate (or PROOF_TERM_SIGN) and the hardened runtime, and notarized with the keychain profile
# "proof", Proof's (or PROOF_TERM_PROFILE). A bare binary cannot be stapled: Gatekeeper asks Apple for its ticket
# online. PROOF_TERM_SKIP_NOTARY=1 stops after the signing.
# Writes proof-term-<version>-aarch64-apple-darwin.tar.gz: the binary, README.md, LICENSE and NOTICE; prints its SHA-256.
set -e
V="${1:?usage: release/mac.sh <version>}"
T=aarch64-apple-darwin; NAME="proof-term-$V-$T"; PROFILE=${PROOF_TERM_PROFILE:-proof}
SIGN=${PROOF_TERM_SIGN:-$(security find-identity -v -p codesigning | awk -F'"' '/Developer ID Application/ {print $2; exit}')}
[ -n "$SIGN" ] || { echo "needs a Developer ID Application certificate in the keychain, or PROOF_TERM_SIGN" >&2; exit 1; }
MACOSX_DEPLOYMENT_TARGET=11.0 cargo build --release --locked --target $T
rm -rf "dist/$NAME" "dist/$NAME.tar.gz"; mkdir -p "dist/$NAME"
cp "target/$T/release/proof-term" README.md LICENSE NOTICE "dist/$NAME/"
B="dist/$NAME/proof-term"
strip "$B"
codesign --force --options runtime --timestamp --sign "$SIGN" "$B"
codesign --verify --strict "$B"
vtool -show-build "$B" | grep -E 'minos|platform'
if [ "$PROOF_TERM_SKIP_NOTARY" != 1 ]; then
  ditto -c -k "$B" "dist/notary.zip"
  # notarytool's --wait ends well whatever Apple says: the submission must say Accepted, else its log
  NOTE=$(xcrun notarytool submit "dist/notary.zip" --keychain-profile "$PROFILE" --wait 2>&1) || { echo "$NOTE" >&2; exit 1; }
  rm -f "dist/notary.zip"; echo "$NOTE" | grep 'status:' | tail -1
  if ! echo "$NOTE" | grep -q "status: Accepted"; then
    SUB=$(echo "$NOTE" | awk '$1 == "id:" {print $2; exit}')
    [ -n "$SUB" ] && xcrun notarytool log "$SUB" --keychain-profile "$PROFILE" >&2
    echo "notarization was not accepted" >&2; exit 1
  fi
fi
tar -czf "dist/$NAME.tar.gz" -C dist "$NAME"
shasum -a 256 "dist/$NAME.tar.gz"
