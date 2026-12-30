# Changelog

## 0.3.1 (2026-12-30)

### Fixed

- `risk` and `rebalance` converted won, yen and other small units into dollars with a rate Yahoo rounds to four decimals (0.0008 instead of 0.00075), so Korean holdings and cash in a dollar report could be off by up to about 7%. The exact opposite pair is used now. `returns` and `tax` were not affected.

## 0.3.0 (2026-12-30)

### Added

- Read-only `risk` and `yahoo_risk`: stock beta, coverage and estimates, exposure by underlying, and arithmetic benchmark-drop impact. Non-stock investments are separated unless explicitly included.
- Ask only the fund questions that could move reported account beta by at least 0.05. Suggest a reference only where the fund's name and observed returns agree. Short histories are marked as estimates, and answered or saved symbols are not asked about again. Apply answers once with `--assume` / MCP `assume`, or keep them locally with `symbol` / `yahoo_remember_fund`.
- Localize all `risk` and `rebalance` report text in English and Korean, with short closing notes and no regression internals in the tables. JSON and MCP results are unchanged.
- Read-only `rebalance` and `yahoo_rebalance`: target the specified instrument's value weight by default; use `--exposure` (MCP: `exposure`) to count the fund's multiple. The preview includes quote time, market state and remaining cash. No orders are placed.
- Read-only `returns` and `yahoo_returns`: money-weighted portfolio returns and calendar-year comparisons with the same cash flows in an index fund.
- Read-only `tax` and `yahoo_tax`: estimate Korean capital-gains tax on foreign-listed share sales across portfolios, without filing anything.

### Fixed

- Use a portfolio's underlying stock markets to choose the default benchmark, with verified index references for Korean-listed funds.
- `dividends`, and the taxes `check` records from it, count the right shares for trades from before a stock split, including positions closed earlier. A symbol whose old rows cannot be matched to a price is left out with a warning.
- Apply separate quote freshness limits to trade sizing and risk; keep daily histories in the shared cache. A parallel burst of Yahoo refusals counts only once.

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
