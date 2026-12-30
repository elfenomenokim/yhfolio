# yhfolio command reference

[Getting started](../README.md) · [Install and sign in](install.md) · [한국어](ko/commands.md)

Run `yhfolio` for the terminal menu. It offers sign-in and, when the account has no portfolios, creation of a portfolio with a name and currency. Use `yhfolio help` for the command list or `yhfolio help add` for import options. All examples use made-up data.

## Enter, review and correct

- `yhfolio add` is guided trade entry. It needs a terminal, doesn't take `--json` or `--apply` without a file, and writes only after the final yes. Press Enter to keep the default in brackets. Pressing Enter at the final prompt means no.
- `buy` and `sell` take a Yahoo symbol, quantity and price. They also accept `--date`, `--portfolio`, `--fee` and `--note`. `deposit` and `withdraw` take a positive amount in the portfolio's currency, date and note. They all preview unless `--apply` is passed.
- Use Yahoo's ticker including punctuation or an exchange suffix, for example `005930.KS`, `BRK-B`, `VOD.L` or `BTC-USD`. Decimal quantities are allowed. Use a decimal point; commas are optional only in groups of three (`60,000` or `1,234,567.5`). For Korean shares try the six-digit code, e.g. `005930` or `247540`, or an English company name. A failed ticker lookup can offer up to five matches. Choose one in the menu or repeat the command with the full ticker (`005930.KS` or `247540.KQ`); the tool never selects a match for you.
- In the menu and in `buy` and `sell`, check the date and weekday in the preview. The default is the local date at the exchange during premarket, regular and after-hours trading. Otherwise it is the exchange date of the last regular trade. If the quote has no usable date, or for cash entries, the default is your computer’s date. To specify a date, use e.g. `--date 2026-12-15`.
- For matching entries, the menu shows the existing row and asks whether to record one more. Enter skips it. A yes includes one more in the preview; the final save question still applies. On the command line, `buy`, `sell`, `deposit` and `withdraw` skip a match unless you add `--again`. Preview it first: `yhfolio buy FERN 2 9.25 --portfolio 1 --date 2026-12-15 --again`. Every `--again --apply` records another entry. Never use it to retry an uncertain save. File imports do not accept this flag.
- For portfolio selection, use the number in the menu, a unique name, or the ID shown by `list`. The `list` command is not numbered; its first portfolio is number 1. The menu, `--portfolio N` and `list` use the same order, with trade portfolios first. You can type the words beside a menu number instead of the number. Without a unique target, a terminal asks you to choose, and a script gets the list instead. If a name conflicts with a list number, type `#2` to choose row 2 in the menu, or use the exact ID from `list` on the command line. Writing to a watch list requires a terminal confirmation even with `--apply`. For repeatable scripts use an ID, since order and names may change.
- Use **Review, correct or delete an entry** in the menu to find a trade or cash entry by number. Type `+` when offered to see older entries. The menu lets you correct date, quantity or price (date and amount for cash), or delete a row after a preview and a yes. Before writing, the tool checks that the same ID still points to the same contents and that entries have not changed. Afterward it verifies entry contents and counts, since counted IDs can be reassigned. If the entry changed since it was shown, it asks you to start again. To fix a wrong ticker or entry type, review and delete that row and add the correct one. A command-line preview shows the entry contents. If Yahoo can renumber the ID (`transaction_lot_N`), use the menu instead of `edit --apply` or `delete --apply`. There is no bulk undo: the import response does not reliably identify which newly read-back rows belong only to that run when identical fills or concurrent edits are possible.

## CSV import

`yhfolio template trades.csv` creates an Excel-friendly header (UTF-8 BOM and Windows line endings) without replacing a file. `yhfolio add trades.csv --portfolio p_41` previews the missing entries after you fill it in. Use a `.csv` extension (case does not matter) and pass the target portfolio number, name or ID. CSV does not store a target portfolio or expected share counts; use JSON if you want the file to carry those.

| Column | Use |
| --- | --- |
| `date`, `type` | Required for every row. The date must be a real calendar day in 2000–2099, written as `20261221`, `2026-12-21` or `2026/12/21`, and cannot be after today on your computer. `03/04/2026` is rejected, not guessed. |
| `symbol`, `quantity`, `price` | Required on `BUY` or `SELL` rows. Use Yahoo's ticker, a positive quantity and a positive price. CSV ticker letters are uppercased as in hand entry. |
| `fee`, `note` | Optional. `fee` is the trade commission, not a cash entry. A blank fee leaves it unspecified; `0` is an explicit zero. A note is stored with the entry. |
| `amount`, `currency` | For `DEPOSIT`, `WITHDRAWAL`, `FEE` or `INCOME`, give a positive amount. The type says which way the cash moves. Optional `currency` is a three-letter code such as `USD`. If blank or absent, the tool reads the portfolio's base currency; it refuses if it can't determine that currency. The tool does not convert amounts between currencies. |

Use UTF-8 (a BOM is fine) or CP949 (Windows Korean). Keep one record per line. Quote cells that contain a comma, and double quotes inside a quoted cell. For example, write a grouped number as `"1,234.50"`. A period is the decimal separator; malformed groups such as `"12,34"` are refused. Keep one column per header, with a blank cell for fields not used on that row. Empty physical lines are skipped. Extra named columns that are not mapped are ignored.

If your broker uses different headers or buy and sell words, map them explicitly. This example was tested with Korean data in UTF-8, UTF-8 with a BOM, and CP949:

```sh
yhfolio add broker.csv --portfolio p_41 --columns 'date=체결일,type=구분,symbol=종목코드,quantity=수량,price=단가,fee=수수료,note=메모' --types 'BUY=매수,SELL=매도'
```

`--columns` maps the fields above to names on the header row (case-sensitive, after trimming outer whitespace). It need only list the names you want to change. `--types` adds aliases for `BUY` and `SELL`; standard types still work and match without regard to ASCII case. The options work only with CSV. A valid header is needed to interpret the records. Once the header is read, yhfolio lists each bad row by its physical line number and refuses the entire file before requesting anything from Yahoo. `--limit` does not skip validation.

CSV and JSON use the same preview, duplicate matching, apply limit and read-back. The preview lists trades in input order. For saving and `--limit`, missing trades come first by date, buys before sales on the same day, then cash entries. A matching fill counts as already entered even if its commission or note differs. Check the differences shown rather than importing it again. Explicit fees are kept as entered; estimated fees use the portfolio currency's precision. Sales exceeding recorded holdings warn rather than blocking short sales or incomplete histories.

Before writing, yhfolio rechecks the portfolio. Yahoo offers no known conditional write, so another change can still arrive between that check and the write.

## JSON import

Put the portfolio ID in the file. For example, this `trades.json` previews the same sample fill as the CSV replay:

```json
{"portfolio":"p_41","trades":[{"type":"BUY","symbol":"FERN","date":"20261215","quantity":2,"price":9.25,"commission":0.05,"note":"Sample fill"}]}
```

```sh
yhfolio add trades.json
```

A JSON file can also have `cash` (entries with `type`, `date`, positive `amount`, `currency` and optional `note`) and `expect` (a map from symbol to the share count your broker shows after these entries). A difference in expected shares is shown in a preview and reported as an error if it remains after the write. It does not undo a write that was already read back.

## Holdings and currency

Choose **See holdings** in the menu for held symbols only, with an option to show sold-out and listed-only symbols. This uses current quantities from Yahoo, not the sum of old trades, when Yahoo returns those quantities. If it has to sum trades for a symbol, it says so and treats minute rounding residue as zero. The script-oriented `show` output is unchanged.

Enter prices in the listing unit shown by Yahoo, not the portfolio's base currency. For example, GBp is pence, not GBP. yhfolio sends that price unchanged. With automatic cash, Yahoo converts it for the cash balance. The daily overdraft check is skipped if the units differ or are unknown. The preview shows the listing name when available. A missing ticker is refused by default. For an old delisted holding, type `/keep` when the symbol is asked again, or add `--allow-delisted SYMBOL` to `buy`, `sell` or a file import for each specific ticker. Yahoo may still reject it. If the quote lookup fails, verify the ticker and unit yourself before answering yes or using `--apply`. A refusal, rest period or expired session still stops the command.

**Cash.** The menu asks whether trades should change cash. `create` uses automatic cash (`AUTO`); `create-test` uses `OFF`. With automatic cash, buys, sales, fees and dividends affect the balance. With it off, only cash entries count. Changing the setting can recalculate the entire history. Without a cash entry Yahoo may show no balance, which is different from zero. Choose **6** to record an actual deposit or withdrawal. Preview shows current cash, not a forecast. After saving, the displayed balance comes from Yahoo. With `AUTO`, Yahoo can recalculate past dividends after a sale. If the balance differs from what the confirmed entries explain, use your broker’s balance. Selling more shares than are on record may not increase Yahoo cash. The tool does not correct it automatically.

The tool checks only the symbols you enter or select for correction and reuses recent quotes. Dash-only and empty notes look the same without changing the saved note. Fees can be recorded per trade or as separate `FEE` entries.

## Portfolio risk and target shares

```sh
yhfolio risk p_41 p_57 --drop 10
yhfolio risk --all --benchmark '^KS11' --capital 5000000 --include-macro
yhfolio rebalance p_41 --target FERN=20 MOSS=10
yhfolio rebalance p_41 --target FERN=20 --fractional --json
yhfolio rebalance p_41 --exposure --target FERN2=40
```

- **Risk.** With no IDs, use the investment portfolios counted in Yahoo's account total; `--all` also includes those set aside, but never watchlists. The first selected portfolio's currency is the reporting currency. The report shows dated Yahoo currency rates used to combine positions and cash. Returns use the currency of the holding or its reference, without exchange-rate moves. The default benchmark follows the market the stocks track, not their listing exchange: a majority of stock value in Korean underlyings selects `^KS11`; a majority in US underlyings selects `^GSPC`, also the fallback for no majority. The report says why. `--benchmark` can replace it. See [verified Korean-listed fund references](korean-fund-references.md), including funds that track US indexes.
- **Beta.** The main figure uses two years of weekly adjusted returns on common dates; the second uses five years of monthly adjusted returns. A setting or a confirmed fund multiple takes precedence over that fund's own history. Short histories are estimates: blend the available history with an explicit or sector proxy, or use the proxy alone below 20 returns. Without a usable beta the row says `unknown`; the report shows coverage and does not assign missing holdings zero. Cash has zero beta and remains in the weight basis even if negative. Use `--capital` to replace value plus cash. The drop is a multiplication on covered positions, not a forecast.
- **Non-stock investments.** Bonds, commodities, currencies, volatility products and crypto are separated from stock beta and the drop by default. Their value still counts in the weight basis. Shares of miners, energy companies and publicly listed crypto businesses are still stocks. Add `--include-macro` to also estimate beta and the drop for these other investments. The report keeps intentional exclusions separate from missing betas.
- **Target shares.** `FERN=20` targets that exact ticker at 20% of value plus cash (or `--capital`), whether or not it is already held. Use `--exposure` only to count the fund's multiple: a 2× fund at a 20% value weight gives 40% exposure. For an underlying held through several instruments, exposure mode lists the held tickers and asks you to choose; it never picks another fund to buy. The first line names the basis and each trade gives the quote time and market state. Rebalance reuses quotes for less than one minute and risk for less than 15 minutes; the last trade itself can be older if the market is closed. Unmentioned positions are unchanged. Trades are rounded to whole shares unless you pass `--fractional`. Cash left is before fees. Nothing is written to Yahoo or sent to a broker.
- **Optional settings.** Add a `symbols` object to `~/.config/yhfolio/config.json`, for example `{"symbols":{"FERN2":{"multiple":2,"underlying":"FERN","kind":"stock"},"MOSS":{"beta":0.9,"proxy":"FERN"}}}`. `kind` may be `stock` or `macro`; all keys are optional. The tool uses dated Yahoo chart prices, applies no cookie to public market-data requests, and keeps the historical charts in the private state folder through the UTC day. `yahoo_risk` and `yahoo_rebalance` expose the same read-only calculations through MCP.
- **Confirm fund details.** Risk asks about at most three holdings, and only if a supported alternative could change account beta by at least 0.05. If the name and price history agree, the report suggests a reference for you to confirm; it does not claim to know the official index. A short price history is marked as an estimate, not a question. Try `--assume '001999.KS=SOXX'` for one risk or rebalance run. Other forms: `--assume 'FERN2=FERN*2'`, `--assume FERN=macro`, `--assume FERN=beta:1.1`. Repeat the flag to combine fields. The report uses your answer even if returns disagree and notes any clear disagreement.
- **Remember locally.** `yhfolio symbol set 001999.KS --underlying SOXX` saves only the supplied fields. Use `yhfolio symbol list` to see them and `yhfolio symbol remove 001999.KS` to forget that entry. The MCP tools accept `assume: {"001999.KS":{"underlying":"SOXX"}}` for one call; `yahoo_remember_fund` saves the answer only in the local config, not Yahoo.

## Compare with your broker

Choose **Compare with your broker** from the menu or run `yhfolio check` in a terminal. It asks for the broker's share count for each current Yahoo holding. It only asks for cash when Yahoo returns a cash balance, and uses the portfolio's cash currency. A currency ticker such as `USD=X` is a holding, not a cash balance. The comparison itself does not fetch dividends, apply a tax rate, convert currency or write anything to Yahoo. Correct share counts first. If only cash differs, check fees, tax, settlement dates and dividend payouts. The menu then offers one entry dated today, with the note `Cash adjustment` or `잔액 조정`. Press Enter to decline. Only a yes records it and checks the entry and balance in Yahoo.

Basic `yhfolio check` stays read-only. To make the same adjustment by file, use `yhfolio template cash.csv` and fill in one row: today’s date, the suggested type (`WITHDRAWAL` reduces cash, `INCOME` increases it), a positive amount, the cash currency and a note such as `Cash adjustment`. Leave the trade fields blank. Preview with `yhfolio add cash.csv --portfolio 1` (use your portfolio number) and add `--apply` only if the row looks right.

For a file instead of questions, use `yhfolio check 1 --broker balances.csv`. The CSV has one row per broker holding and, if Yahoo tracks it, one cash row. Leave out thousands separators. Use zero if a holding was sold or there is no cash. A Yahoo holding omitted from the file is marked “not supplied”, not assumed sold.

```csv
symbol,shares,cash
FERN,27,
MOSS,6,
,,43.90
```

### Dividend tax and cash adjustments (optional)

Only use this if you want to account for dividend withholding. Configure the portfolio's own terms in [settings](#settings), then give `check` a JSON broker snapshot. For example, save `{"cash": 43.90, "shares": {"FERN": 27, "MOSS": 6}}` as `broker.json` and run `yhfolio check p_41 --broker broker.json`. An optional `unpaid` list of `symbol` and `ex_date` pairs identifies dividends not received by the broker yet.

The detailed result lists share differences, missing withholding and a cash remainder. With `--apply` it enters missing taxes. With both `--adjust` and `--apply`, it can also enter a cash correction. Compare with what your broker actually withheld and investigate the remainder before applying. The tool refuses an adjustment if it cannot read or match a dividend.

## Portfolio returns

```sh
yhfolio returns p_41
yhfolio returns p_41 --year 2025 --json
```

- Counts recorded purchases, sales, trade commissions and dividends, ending with the value of the remaining shares. It shows the money-weighted annual return (XIRR) since the first trade for spans of a year or longer. For shorter spans and calendar-year rows, it shows the return for the period.
- The index comparison puts the same contributions and withdrawals into an index fund: the S&P 500 with dividends (SPY, in the portfolio's currency), or KODEX 200 when more than half of the money put into stocks tracks the Korean market. A Korean-listed S&P 500 fund counts as US. `--benchmark SYMBOL` chooses another. A second figure including idle cash is available when Yahoo tracks cash, trades move the balance and recorded deposits cover the purchases.
- Dividends count before tax on the ex-date. `INCOME` cash entries are not counted. Where the trade prices show that old rows are on their original share basis, the report adjusts them for splits and notes it. Ratios that do not look like a share split, such as a spin-off or a 5% stock dividend, are named and not applied. At a year boundary, a delisted holding with no Yahoo prices uses its nearest recorded trade price within 60 days; the report names the trade. Without a usable price, the affected period has no figure.

## Korean capital-gains tax estimate

```sh
yhfolio tax p_41 p_57 --country kr --year 2025
yhfolio tax p_41 --country kr --year 2025 --other-gain -400000
```

- For Korean-resident individuals who are not large shareholders. Estimates tax on a year's net gains from foreign-listed shares, with one ₩2,500,000 deduction for the person and a combined 22% on the taxable amount. Include every account, or enter the aggregate additional gain/loss in won with `--other-gain`. Not advice or a filing.
- Uses the settlement year in Korea, so a sale near year-end can count in the next year. Yahoo's prior daily close substitutes for the official base exchange rate. The calendar knows January 1 but does not model other Korean holidays.
- Shows first-in-first-out and moving-average results when they differ; check which method your broker uses. Crypto-assets are left out. Gains on exchange-traded notes (ETNs) are counted and named, because they may be taxed as dividend income; the same can hold for a fund that is not a company-type fund, so ask your broker. Shares received as a gift are treated as ordinary purchases. Domestic listings, costs other than trade commissions, RIA or other reliefs, foreign tax and dividends are not included.

`risk`, `rebalance`, `returns`, `tax` and `dividends` share the day's Yahoo charts. A history request starts six years back, or earlier when the report needs an older recorded trade. Holdings excluded from beta are priced without requesting beta history. Human-readable returns and tax tables use the existing language choice (`YHFOLIO_LANG=en` or `ko` overrides it); JSON fields stay the same.

## Advanced commands

`show` gives shares and cash. `yhfolio tx 1` lists trades. For cash entry IDs use `yhfolio tx 1 --cash --limit 100` (replace 1 with your portfolio number or ID). The ID is just before the note; in `--json` it is `data.entries[].id`. Menu **2** lists both trades and cash entries for correction or deletion. The script-oriented `edit` and `delete` take an entry ID. `export` saves every portfolio and all entries to a private JSON file. Keep it out of issue reports and Git. Use `create-test` when trying changes away from your main portfolios. `drop-test` removes only empty portfolios with the test prefix. Even a cash row with a zero balance prevents removal. If only a listed symbol remains, preview `yhfolio remove-symbol PORTFOLIO_ID SYMBOL`, then add `--apply` if correct. Check the displayed portfolio before deleting it.

## Settings

Settings are optional for a basic import and live in `~/.config/yhfolio/` (`%USERPROFILE%\.config\yhfolio\` on Windows with the usual home setting). `config.json` sets the default profile, login method, notes and browser path; see [config.example.json](../config.example.json). `--profile` selects a different saved sign-in for the current command.

`accounts.json` is keyed by profile and portfolio ID. An account record includes `buy_rate`, `sell_rate` and `sell_tax_rate`, as decimal ratios or zero values. yhfolio uses these to estimate commission when the import does not give one. For an optional dividend-tax check using a JSON snapshot, give both `dividend_tax_rate` and a start date `dividend_tax_since` as `YYYYMMDD`. Basic comparison does not use either setting. Use your own rates, not the made-up values used in the local demo:

```json
{"default":{"p_41":{"buy_rate":"0","sell_rate":"0","sell_tax_rate":"0","dividend_tax_rate":"0.12","dividend_tax_since":"20261220"}}}
```

`check` recognizes earlier tax entries by note, date and type. Changing `notes.dividend_tax` can make entries recorded under the previous wording appear missing. The runtime state folder, `~/.local/state/yhfolio/`, also stores request pacing and the daily public chart cache used for dividends.

## JSON output

Pass `--json` for one stdout document describing the command result, even on an error. The exit code stays the same: `0` on success, `1` on a command failure, `2` on a usage error, `130` for Ctrl-C during a write command. Help and version stay plain text. `profile` is the chosen profile when known, and `mode` is `read`, `preview` or `apply`.

- `ok` says whether the command finished successfully. `error` is null or carries `code` and `message`; `warnings` is an array.
- `data` is specific to the command. `add` puts its plan in `data.plan`; a confirmed `--apply` also returns `data.read_back`. `data.plan.cash_after` stays `null` because a plan cannot predict cash. On an interrupted or failed write, `data.progress.attempted` counts entries sent and `confirmed` counts only entries verified by reading them back. Check the actual portfolio before repeating an import. Existing rows are skipped.
- `yahoo_changed` is `false`, `true`, or `"unknown"` when a change was sent and not confirmed. Read the portfolio before a new attempt if it's `"unknown"` or there is a read-back error. Don't treat every nonzero exit as proof that nothing happened.

## MCP server

`yhfolio mcp` serves AI apps over stdin and stdout; `yhfolio --profile NAME mcp` uses another saved sign-in.

| Tool | What it does |
|---|---|
| `yahoo_sign_in` | Signs in the way the profile last did, normally in a window for the person |
| `yahoo_portfolios`, `yahoo_holdings`, `yahoo_transactions`, `yahoo_dividends` | Read values, gains, trades and dividends |
| `yahoo_risk`, `yahoo_rebalance` | Benchmark sensitivity and hypothetical target shares; rebalance uses value weights unless `exposure` is true |
| `yahoo_remember_fund` | Remember the supplied fund details in the local config only; does not require `--allow-save` |
| `yahoo_returns`, `yahoo_tax` | Returns beside an index and a Korean tax estimate |
| `yahoo_compare` | Compares shares and cash with the broker's |
| `yahoo_preview`, `yahoo_preview_csv` | Work out the missing entries; nothing is saved |
| `yahoo_save` | Saves one preview by its `preview_id`; listed only with `--allow-save` |

A preview is saved at most once. A save that takes long goes on by itself, and the same `preview_id` returns its result. Edits, deletions and tax entries stay on the command line.

## Build from source

Use Rust 1.89 or newer and native C build tools for the TLS dependency. From the source folder, run `cargo build --release --locked`. The binary is in `target/release`; add that directory to your PATH or copy the program to the folder you already use for command-line tools.

## Rust library

The `yhfolio` library does not print. Read with `Session` methods or use `plan_*` then `apply_*` to change a portfolio. See [examples/overview.rs](../examples/overview.rs). CSV parsing is a CLI input path; Rust callers can construct `Orders` directly.
