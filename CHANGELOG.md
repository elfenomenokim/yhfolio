# Changelog

## 0.2.0 (2026-12-30)

### Added

- `yhfolio mcp`: Claude, Codex and other AI apps can read portfolios, preview trades and compare with a broker. Saving needs `--allow-save` and an earlier preview.
- Portfolios and holdings carry Yahoo’s value now, gain today and in total, and weight in `--json`.

### Fixed

- `yhfolio login` opens the window again when Yahoo no longer accepts the sign-in it kept, instead of reporting success.
- Sign-in messages say what happened and which command to run.

## 0.1.0 (2026-12-30)

### Added

- First release of yhfolio under the MIT license.
- Read, export, edit and compare Yahoo Finance portfolios. Changes preview by default and are read back after applying.
- Start from a terminal menu, enter a single trade with a command or guided questions, and review recent entries by number.
- Compare shares and cash interactively or from CSV, without tax settings.
- Import trades and cash from JSON or CSV, with custom broker headers and buy/sell labels, UTF-8 and CP949. Generate a blank Excel-friendly CSV without overwriting a file.
- macOS universal and Windows x64 downloads.
