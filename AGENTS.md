## Set up for a user

1. Work in the person's own desktop session. Run `yhfolio --version`.
   If it prints `yhfolio 0.1.0`, skip the install. No Rust or Python runtime is needed for the archive.
   Check `uname -sm` on macOS (Darwin arm64 or x86_64), or
   `[System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture` in Windows PowerShell (X64).
   Don't offer untested platforms as supported.
2. In an empty download folder, get the matching release and checksum. On macOS:
   ```sh
   base=https://github.com/elfenomenokim/yhfolio/releases/latest/download
   name=yhfolio-0.1.0-macos-universal
   curl -fLO "$base/$name.tar.gz" && curl -fLO "$base/SHA256SUMS.txt"
   grep -F "  $name.tar.gz" SHA256SUMS.txt | shasum -a 256 -c -
   ```
   Only on an exact OK, run `tar -xzf "$name.tar.gz"`, then `cd "$name"` and
   `export PATH="$PWD:$PATH"` in this shell. On Windows instead:
   ```powershell
   $base = 'https://github.com/elfenomenokim/yhfolio/releases/latest/download'
   $name = 'yhfolio-0.1.0-windows-x64'
   Invoke-WebRequest "$base/$name.zip" -OutFile "$name.zip"
   Invoke-WebRequest "$base/SHA256SUMS.txt" -OutFile SHA256SUMS.txt
   $hash = (Get-FileHash "$name.zip" -Algorithm SHA256).Hash
   if ((Get-Content SHA256SUMS.txt) -notcontains "$hash  $name.zip") { throw 'Checksum mismatch' }
   Expand-Archive "$name.zip" -DestinationPath .
   $env:Path = "$(Resolve-Path $name);$env:Path"
   ```
   Check `yhfolio --version`. For a permanent user PATH or a security prompt, follow
   [installation](docs/install.md). Never switch off OS protections.
   Before the first release, from a source checkout with Rust 1.89+ and C tools,
   use `cargo install --path . --locked` instead. Do not substitute a similarly named package.
3. Check for Chrome, Edge or Chromium. On macOS run
   `ls -d /Applications/{Google\ Chrome,Microsoft\ Edge,Chromium}.app`; one match suffices.
   In PowerShell check `Test-Path "${env:ProgramFiles(x86)}\Microsoft\Edge\Application\msedge.exe"`
   or `Test-Path "$env:ProgramFiles\Google\Chrome\Application\chrome.exe"` for True.
   Also check the user's Applications or LocalAppData folder. For a custom location set
   `browser` in [config.json](config.example.json) to the executable path.
   If none is installed, obtain [Chrome](https://www.google.com/chrome/) or
   [Edge](https://www.microsoft.com/edge/download) for the OS and run the installer with permission.
4. Run `yhfolio list --json`. If signed out or there is no session, run `yhfolio login`.
   The person must handle only these steps:
   - “In the Yahoo window, sign in to your own account or create one. Keep Stay signed in checked and complete any verification there.”
   - If the OS asks: “Only approve the verified program if you trust it. Tell me if the system blocks it.”
   Never request, read, share or log cookies, passwords, verification codes or the saved session.
5. Verify with `yhfolio list --json`: exit 0, `ok: true` and `data.portfolios` (an empty array is valid).
   Do not create anything to test. For the first portfolio, offer the `yhfolio` menu.
   If the check fails, in order:
   - Command not found: use the extracted program by full path or repair PATH.
   - `no_browser` or `window_closed`: check step 3 and let the login finish.
   - `no_session` or `signed_out`: check the selected profile, run `yhfolio login --fresh` and verify again.
   - `refused` or `resting`: stop for the stated period. Don't retry through another route.

## With the person's records

1. Run `yhfolio list --json` and have the person identify the target profile and portfolio. Use its returned ID, not a demo ID.
2. For a broker screenshot or pasted message, extract only visible, supplied fills: exchange-qualified symbol, side, fill date, quantity, price, and any stated fee or note. Ask about unreadable or ambiguous fields; do not guess, include a total as a fill, or assume a currency. Do not send a screenshot to another service without the person's request.
3. Put the agreed rows in a private CSV or JSON file using the [input format](docs/commands.md#csv-import). Run `yhfolio add FILE --portfolio ID --json` for CSV, or put the ID in JSON and omit `--portfolio`. Do not pass `--apply` yet. Show the person the target, each planned row, skipped counts and warnings. Point out estimates or unknowns.
4. Apply the same input only after the person explicitly says yes to those changes. Inspect the new `data.read_back`. If `yahoo_changed` is `"unknown"` or read-back failed, read the portfolio before any new attempt. Respect refusals and rest periods.
5. Keep screenshots, exports, CSV, JSON snapshots and session files private. Use fake data in tests and bug reports. The CLI does not read images or call AI.

## Working in the repo

- Rust 1.89+, C toolchain for TLS. The macOS sign-in tests need a Chrome-family browser and OpenSSL.
- `src/main.rs` dispatches the CLI; `entry.rs` guides questions; `plan.rs` and `changes.rs` plan and verify writes.
- Preserve command names, JSON fields, exit codes and read-only previews. Never retry an uncertain write.
- Use only the local stand-in with made-up data. Never point tests at a real Yahoo account.
  The stand-in is debug-only: no release binaries or `YHFOLIO_TEST_BIN` for test runs.

```sh
cargo build --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo test --locked --manifest-path release/Cargo.toml
```

See [demo replay](docs/demo/README.md), [commands](docs/commands.md) and [packaging](CONTRIBUTING.md).
