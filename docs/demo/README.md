# Demo pictures

The light and dark GIFs show guided entry in English and Korean. The frames come from real PTY transcripts in `tests/demo.rs`, against a local stand-in with made-up data.

## Record an interactive session

Use the debug build from the source folder in a terminal, with Rust and Cargo installed. Do not pass `--release` or set `YHFOLIO_TEST_BIN`: release binaries always target Yahoo and cannot use the stand-in.

```sh
cargo test --locked --test demo record_menu -- --ignored --exact --nocapture
```

For Korean, set `YHFOLIO_LANG=ko` before running the command. Choose **1**, then **2** for the sample KRW portfolio. Enter `buy` (Korean: `매수`), `005930`, `1` for Samsung Electronics, `1` share, `60,000` and `2026-12-15`. Press Enter to preview, then answer `yes` (Korean: `예`). You can confirm changes: this test starts a local stand-in with a temporary home and made-up account. Nothing goes to Yahoo. Choose **0** to exit; the next run starts fresh. This recording launcher is not in the installed program.

## Replay the examples

Run the automated menu and import examples from the source folder:

```sh
cargo test --locked --test demo -- --nocapture
```

No browser or account is needed. The test uses a temporary home, a fake cookie export and a loopback server. Do not replace them with your own data.
