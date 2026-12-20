#!/bin/bash
# Build step of the extension xshare (run by tools/ext/mkext-install.sh of
# the XeeonOS repository in its Arch container, as root): check and compile
# the programs `xshare` (service and command line) and `xshare-window` (the
# GTK 4 window, source/window/) and put them into the extension. Rust comes
# from the same Arch snapshot; --locked: exactly the crates of Cargo.lock.
# A format, lint or unit test failure stops the build.
#
# Usage: build.sh <extension tree> <Arch snapshot>
set -euo pipefail
root=${1:?tree missing}
pacman --config /tmp/pacman.conf --cachedir /cache --noconfirm -Syuu >/dev/null
pacman --config /tmp/pacman.conf --cachedir /cache --noconfirm --needed -S rust gcc pkgconf gtk4 libadwaita >/dev/null
src=/src/extensions/xshare/source
export CARGO_HOME=/work/cargo-home CARGO_TARGET_DIR=/work/xshare-target
cd "$src"
cargo --version
cargo fmt --check
cargo clippy --workspace --all-targets --locked --quiet -- -D warnings
cargo test --workspace --locked --quiet
cargo build --workspace --release --locked --quiet
install -Dm0755 "$CARGO_TARGET_DIR/release/xshare" "$root/usr/bin/xshare"
install -Dm0755 "$CARGO_TARGET_DIR/release/xshare-window" "$root/usr/bin/xshare-window"
rm -rf "$CARGO_TARGET_DIR"
