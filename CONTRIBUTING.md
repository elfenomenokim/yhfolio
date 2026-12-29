# Contributing to yhfolio

## Before you start

For a bug, include the command, version, operating system and a small made-up file that reproduces it. Do not use a real portfolio, trade, cookie or browser profile. For a security issue, follow [SECURITY.md](SECURITY.md). Discuss large changes in an issue first.

## Build and test

Use Rust 1.89 or newer and the native C toolchain for the TLS dependency. The browser sign-in tests use a local test page; they need an installed Chrome-family browser and `openssl` when testing on macOS. They never need a Yahoo account.

```sh
cargo build --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --manifest-path release/Cargo.toml
```

## Submit a patch

Keep JSON keys, error codes, exit codes and preview/apply behavior stable. Add a regression test when fixing behavior, and note which platforms you did not try. Use the [demo replay](docs/demo/README.md) when changing the README examples.

Include a changelog entry for user-visible changes. Check both languages when editing the menu.
Use debug tests only with the stand-in. Release binaries always connect to Yahoo for portfolio commands.

## Build release files

On macOS, use rustup with the two macOS targets and `x86_64-pc-windows-msvc`, Apple's command line tools, and `cargo-xwin` with LLVM and CMake for the Windows cross-build. Run `bash release/build.sh`. It writes archives and `SHA256SUMS.txt` under `release/dist` without uploading anything.

Check the crate with `cargo package --locked` from a clean checkout. For a local wheel, install
[maturin](https://www.maturin.rs/) 1.17.3 and run these commands on the build host:

```sh
cargo run --quiet --locked --manifest-path release/Cargo.toml -- "$(rustc -vV | awk '/^host:/ {print $2}')" > THIRD-PARTY-LICENSES.txt
maturin build --release --locked --out dist
```

The wheels workflow collects the notices for each target, installs the wheels and runs offline checks.
It does not publish to PyPI. Registry uploads and GitHub releases are separate steps.
