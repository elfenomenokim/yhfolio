<div align="center">

<img src="https://raw.githubusercontent.com/elfenomenokim/yhfolio/main/docs/logo.svg" width="96" height="96" alt="Two ledgers with a check mark">

# yhfolio

**Let your AI keep your stock portfolio.**

"How much did all my accounts make today?" "Add the fills in this screenshot." Say it to Claude or Codex, and yhfolio reads and records your Yahoo Finance portfolios. No broker connection needed. It also works without an AI.

[한국어](https://github.com/elfenomenokim/yhfolio/blob/main/README.ko.md) · Windows and macOS · [First use](#first-use) · [Use with AI](#let-an-ai-do-it) · [Commands](#command-line)

[![PyPI](https://img.shields.io/pypi/v/yhfolio?color=06765b)](https://pypi.org/project/yhfolio/) [![crates.io](https://img.shields.io/crates/v/yhfolio?color=06765b)](https://crates.io/crates/yhfolio) [![MIT](https://img.shields.io/badge/license-MIT-06765b)](https://github.com/elfenomenokim/yhfolio/blob/main/LICENSE)

</div>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/elfenomenokim/yhfolio/main/docs/demo/dark.gif">
    <img src="https://raw.githubusercontent.com/elfenomenokim/yhfolio/main/docs/demo/light.gif" width="840" alt="Example: choosing an existing portfolio, entering one Samsung share at 60,000 won and checking that Yahoo saved the entry.">
  </picture>
</p>

## Let an AI do it

Connect it once, then just say:

> How much did all my accounts make today?

> (with a screenshot of your fills) Add these to my Yahoo portfolio.

Values, gains, weights and past dividends are Yahoo’s figures. With several brokers, keep one Yahoo portfolio per account and see them together.

The AI reads the trades and shows you yhfolio's preview. Trades already in Yahoo are skipped, and **it saves after you say yes.** An AI can misread a number, so check each quantity and price.

- **Claude Code:** `claude mcp add yhfolio -- yhfolio mcp --allow-save`
- **Codex:** `codex mcp add yhfolio -- yhfolio mcp --allow-save`
- **Claude Desktop:** open **Settings → Developer → Edit Config**, add this and restart the app. `command` is the full path of the program you downloaded. Write each `\` of a Windows path twice.

  ```json
  {"mcpServers": {"yhfolio": {"command": "C:\\yhfolio\\yhfolio.exe", "args": ["mcp", "--allow-save"]}}}
  ```

Without `--allow-save` the AI can only read and preview. You sign in yourself in the window yhfolio opens, so the AI never gets your password. The portfolios and trades it reads are sent to the AI service you use.

## First use

**On Windows, start with a double-click.** You don't need to type commands. You'll need your Yahoo account and Chrome, Edge or Chromium.

### 1. Open the program

On the [release page](https://github.com/elfenomenokim/yhfolio/releases/latest), click **Assets** if the list is collapsed. Download `yhfolio-0.3.0-windows-x64.zip`. Most Windows PCs use x64. Skip the **Source code** links. [Check the download or understand a security prompt](https://github.com/elfenomenokim/yhfolio/blob/main/docs/install.md)

Right-click the ZIP and choose **Extract All**. In the extracted folder, double-click `yhfolio.exe`. If you see just `yhfolio`, look for the file with type **Application**. At each question, type your answer and press Enter.

**On a Mac, only these two steps differ:**

1. Get `yhfolio-0.3.0-macos-universal.tar.gz` from the same page. [Check the file](https://github.com/elfenomenokim/yhfolio/blob/main/docs/install.md#check-and-open-the-mac-download) and unpack it.
2. In Terminal, type `cd` and a space. Drag in the extracted folder, press Return, type `./yhfolio` and press Return.

### 2. Sign in to Yahoo

**yhfolio saves your sign-in cookies, not your password, on this PC without encryption.** Don't use a shared computer. To remove it, close yhfolio and its sign-in window. Paste `%USERPROFILE%\.local\state` into File Explorer's address bar and press Enter. Delete **only the `yhfolio` folder**. Your portfolio stays in Yahoo. [Mac or custom locations](https://github.com/elfenomenokim/yhfolio/blob/main/docs/install.md#remove-the-saved-sign-in)

Answer **yes** at `Sign in now`. Sign in again in the separate browser window, even if you're already signed in elsewhere. Leave **Stay signed in** checked. Then return to the yhfolio window.

**If you already have a Yahoo portfolio, the menu appears.** Use your existing portfolio. Only an account with no portfolios gets the setup questions. In that case, enter a name and currency, such as `KRW` for Korean won. Decide whether trades should change the balance shown in Yahoo. This doesn't affect your brokerage account. Answer **yes** to `Create it in Yahoo?`.

### 3. Enter a past trade

Suppose you bought one Samsung Electronics share for 60,000 won on December 15, 2026. **Use your own trade if you plan to save it.** Type `/cancel` to go back.

1. At `Choose a number [0]`, type **1** for **Add trades**.
2. If you see `Portfolio number or name`, enter **the number of your existing portfolio**. The example uses **2** for the KRW portfolio. If there's only one, the program skips this question.
3. `Buy or sell [buy]` → **buy**
4. `Yahoo symbol (e.g. AAPL, 005930.KS)` → **005930**
5. Under `Choose a ticker for 005930.`, type **1** if you see `1. 005930.KS  Samsung Electronics`.
6. `Quantity (e.g. 0.5)` → **1** share. Type just the number.
7. `Unit price (KRW)` → **60,000** per share.
8. `Trade date at the exchange (e.g. 2026-12-15)` → **2026-12-15**. Type the actual trade date even if you see a different day in brackets.
9. `Add another trade?` → **Press Enter without typing anything.**

If there's already a matching entry, you'll be asked whether to record one more. Press Enter to skip it unless it's a separate fill.

### 4. Check the preview and save

Check the portfolio name above `Preview:`, then the date, symbol, quantity and price below it. Here's the example:

> 2026-12-15 (Tue)  BUY 1 005930.KS (Samsung Electronics) at 60,000 KRW

If anything is wrong, press Enter at `Save these in Yahoo?` to return to the menu without saving. Choose **1** to start again.

If everything is correct, answer **yes**. **No order goes to your broker.** Keep the window open until you see **Confirmed in Yahoo: 1 entry saved.** To correct a saved entry, choose **2** in the menu.

In [Yahoo Finance](https://finance.yahoo.com/portfolios/), go to **My Portfolio → the portfolio you chose → Holdings**. Expand **005930.KS** and open **Transactions** to see your purchase.

## Three things to try

- Preview several trades at once with the [CSV import command](https://github.com/elfenomenokim/yhfolio/blob/main/docs/commands.md#csv-import).
- **2. Review, correct or delete an entry** to fix a price or date by row number.
- **3. Compare with your broker** to check the share counts and cash on your statement against Yahoo.

## Why

- **Keep the portfolio you already use.** If your file lists two identical fills and Yahoo has one, the preview proposes just one more.
- **Work from a statement or a spreadsheet.** Answer the menu questions or map your broker's CSV headers and words for buy and sell.
- **Use the exchange's calendar.** If it's already Wednesday where you live but New York is still trading on Tuesday, a US stock defaults to Tuesday.
- **After you save, yhfolio shows the trades and cash balance Yahoo recorded.** Choose **3** to compare share counts and cash with your broker.

## Command line

**Skip this section if you double-click the program.** To use a terminal, [set up PATH](https://github.com/elfenomenokim/yhfolio/blob/main/docs/install.md#optional-command-line-setup) or see [one-line installation with uv or Cargo](https://github.com/elfenomenokim/yhfolio/blob/main/docs/install.md#one-line-install).

After signing in, run these one line at a time to see the version, list portfolios and preview two purchases. They don't save trades.

`yhfolio --version`<br>
`yhfolio list`<br>
`yhfolio buy AAPL 2 225.50 --portfolio 1`<br>
`yhfolio buy 005930.KS 1 60,000 --portfolio 1`

The first row in `list` is number 1. Replace the number in `--portfolio 1` with yours. You can leave out `--portfolio 1` if you have only one portfolio.

For a risk check, `yhfolio risk --drop 10` shows beta and the arithmetic effect of a market drop. `yhfolio rebalance p_41 --target FERN=20` shows the shares and cash needed for a hypothetical target (an invented portfolio and ticker). Neither command writes to Yahoo or places an order. See [risk and target shares](docs/commands.md#portfolio-risk-and-target-shares). Use [returns](docs/commands.md#portfolio-returns) to compare with an index or [tax](docs/commands.md#korean-capital-gains-tax-estimate) to estimate Korean tax on foreign-listed share sales.

If a fund's details could materially change beta, yhfolio asks what it tracks. Correct it for one calculation or remember the answer locally for next time.

## Know before you use it

- No orders go to your broker. Previews query Yahoo. Saving sends your entries, including notes, to Yahoo.
- If Yahoo changes how you connect, the tool may stop working. If Yahoo refuses a request, wait for the time shown.
- If a save stops, check Yahoo first. If yhfolio can't confirm a save, it won't send the same trade again on its own. There's no batch undo.
- One-line changes and imports need `--apply` to save. Use `--again` for a separate identical fill, never to retry an uncertain save.

## Links

[Installation and sign-in](https://github.com/elfenomenokim/yhfolio/blob/main/docs/install.md) · [CSV import](https://github.com/elfenomenokim/yhfolio/blob/main/docs/commands.md#csv-import) · [Cash and dividend tax](https://github.com/elfenomenokim/yhfolio/blob/main/docs/commands.md#compare-with-your-broker) · [Commands and Rust library](https://github.com/elfenomenokim/yhfolio/blob/main/docs/commands.md) · [Development](https://github.com/elfenomenokim/yhfolio/blob/main/CONTRIBUTING.md)

If this helped you, [star the project](https://github.com/elfenomenokim/yhfolio) so other investors can find it. [Report a problem](https://github.com/elfenomenokim/yhfolio/issues) with made-up data. [Report security concerns privately](https://github.com/elfenomenokim/yhfolio/blob/main/SECURITY.md).

[MIT license](https://github.com/elfenomenokim/yhfolio/blob/main/LICENSE) · yhfolio is not affiliated with Yahoo.
