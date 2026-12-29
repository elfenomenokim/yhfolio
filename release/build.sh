#!/usr/bin/env bash
# Adapted from docpass. Builds into release/dist on macOS; uploads nothing.
# Use an absolute CARGO_TARGET_DIR to keep build products outside the checkout.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DIST="$ROOT/release/dist"
cd "$ROOT"
export PATH="$(dirname "$(rustup which cargo)"):$PATH:$HOME/.cargo/bin"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/target}"
VERSION="$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)"
REMAP="--remap-path-prefix=$HOME=/build --remap-path-prefix=$ROOT=/build/yhfolio --remap-path-prefix=$CARGO_TARGET_DIR=/build/target"

build() { # Rust target, then any cargo subcommand before build
  local target="$1"; shift
  if ! rustup target list --installed | grep -qx "$target"; then
    printf 'Install the Rust target first: rustup target add %s\n' "$target" >&2
    return 1
  fi
  cargo "$@" build --release --locked --target "$target"
}

folder() { # output name, binary path, then Rust targets for licence texts
  local out="$stage/$1"
  mkdir -p "$out/docs/demo" "$out/docs/ko" "$out/examples"
  install -m 755 "$2" "$out/"
  install -m 644 LICENSE README.md README.ko.md AGENTS.md config.example.json "$out/"
  install -m 644 docs/commands.md docs/install.md docs/logo.svg "$out/docs/"
  install -m 644 docs/ko/{commands,install}.md "$out/docs/ko/"
  install -m 644 examples/overview.rs "$out/examples/"
  install -m 644 docs/demo/*.gif "$out/docs/demo/"
  cargo run --quiet --locked --manifest-path release/Cargo.toml -- "${@:3}" > "$out/THIRD-PARTY-LICENSES.txt"
}

macos() {
  local name="yhfolio-$VERSION-macos-universal"
  CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/build" RUSTFLAGS="$REMAP" build aarch64-apple-darwin
  CFLAGS="${CFLAGS:-} -ffile-prefix-map=$HOME=/build" RUSTFLAGS="$REMAP" build x86_64-apple-darwin
  lipo -create "$CARGO_TARGET_DIR"/{aarch64,x86_64}-apple-darwin/release/yhfolio -output "$stage/yhfolio"
  codesign --force --sign - --identifier yhfolio "$stage/yhfolio"
  folder "$name" "$stage/yhfolio" {aarch64,x86_64}-apple-darwin
  tar --format ustar --uid 0 --gid 0 --uname root --gname root --no-mac-metadata \
    -czf "$stage/$name.tar.gz" -C "$stage" "$name"
  mv -f "$stage/$name.tar.gz" "$DIST/"
}

windows() {
  local name="yhfolio-$VERSION-windows-x64" target=x86_64-pc-windows-msvc
  # AWS-LC's C sources also embed __FILE__; clang-cl takes Clang flags via /clang:.
  CFLAGS="${CFLAGS:-} /clang:-ffile-prefix-map=$HOME=/build" \
    RUSTFLAGS="-C target-feature=+crt-static $REMAP" build "$target" xwin
  folder "$name" "$CARGO_TARGET_DIR/$target/release/yhfolio.exe" "$target"
  (cd "$stage" && zip -q -X -r "$name.zip" "$name")
  mv -f "$stage/$name.zip" "$DIST/"
}

mkdir -p "$DIST"
# Stage on the same filesystem so the final archives can be renamed into place.
stage="$(mktemp -d "$DIST/.stage.XXXXXX")"
trap 'rm -r -- "$stage"' EXIT
case "${1:-all}" in
  macos | windows) "$1" ;;
  all) macos; windows ;;
  *) echo "usage: $0 [macos|windows|all]" >&2; exit 2 ;;
esac
shopt -s nullglob
(cd "$DIST" && shasum -a 256 yhfolio-"$VERSION"-*.{tar.gz,zip}) > "$stage/SHA256SUMS.txt"
mv -f "$stage/SHA256SUMS.txt" "$DIST/"
