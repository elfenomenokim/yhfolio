# Installation and sign-in

[First use](../README.md#first-use) · [Commands](commands.md) · [한국어](ko/install.md)

**On Windows, just extract the ZIP and double-click `yhfolio.exe`.** You don't need to move the folder or edit PATH. You need a Yahoo account and Chrome, Edge or Chromium.

## Check and open the Windows download

Most Windows PCs use x64. Open **Settings → System → About → System type** and look for “x64-based processor”. Windows on ARM is untested.

1. Expand **Assets** on the [release page](https://github.com/elfenomenokim/yhfolio/releases/latest). Save `yhfolio-0.1.0-windows-x64.zip` and `SHA256SUMS.txt` in the same folder. Don't choose **Source code**.
2. Open that folder in File Explorer. Click the address bar, type `powershell` and press Enter. Paste this line into the window that opens, then press Enter.

   ```powershell
   $f = 'yhfolio-0.1.0-windows-x64.zip'; if ((Get-Content .\SHA256SUMS.txt) -contains "$((Get-FileHash $f -Algorithm SHA256).Hash)  $f") { 'Match' } else { 'Mismatch' }
   ```

3. `Match` means the file matches the one on the release page. It doesn't prove the program is safe. **If you see `Mismatch` or an error, don't run it.**
4. If you see `Match`, close PowerShell. Right-click the ZIP and choose **Extract All**. Inside the extracted folder, double-click `yhfolio.exe`. If Windows hides file extensions, look for **yhfolio** with type **Application**.

**If a warning appears:** This build is unsigned. If SmartScreen says **Windows protected your PC** for the verified download, and you trust it, choose **More info > Run anyway** when offered. If Windows reports malware, or the run button is unavailable because of Smart App Control or a work policy, stop without turning protections off. See [Microsoft's SmartScreen guide](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation).

## Check and open the Mac download

1. For Apple silicon or Intel, get `yhfolio-0.1.0-macos-universal.tar.gz` and `SHA256SUMS.txt` under **Assets** on the [release page](https://github.com/elfenomenokim/yhfolio/releases/latest). If your browser extracts it automatically, keep the original archive too.
2. In Terminal, type `cd` and a space. Drag the folder containing both downloads from Finder into Terminal and press Return. Paste this line and press Return.

   ```sh
   shasum -a 256 yhfolio-0.1.0-macos-universal.tar.gz
   ```

3. Compare the first 64 characters with the start of the `macos-universal.tar.gz` line in `SHA256SUMS.txt`. **If they differ, don't run the program.**
4. Unpack the archive. Type `cd` and a space again, drag in the folder containing the executable, press Return, then run `./yhfolio`.

**If a warning appears:** The binary is not notarized. If macOS says the developer couldn't be verified or Apple couldn't check the app, and you trust the verified download, open **System Settings > Privacy & Security**, scroll to **Security**, select **Open Anyway**, then confirm **Open** (authenticate if asked). The button appears after attempting to open the program. Try `./yhfolio` again. Do not override a warning that the app is damaged or will damage your Mac. See [Apple's instructions](https://support.apple.com/en-us/102445).

## Remove the saved sign-in

Treat saved cookies like a password. They aren't encrypted. Never share a browser profile, saved session or cookie export. The first time, sign in directly in the separate window that yhfolio opens, even if you're signed in elsewhere.

To sign out of yhfolio, close the program and its sign-in window. Go to the location below and delete **only the folder named `yhfolio`**. This clears all yhfolio sign-ins and cached data, not your Yahoo portfolios or regular browser sign-in.

- **Windows:** Paste `%USERPROFILE%\.local\state` into File Explorer's address bar and press Enter. If you've set a separate `HOME`, use `%HOME%\.local\state` instead.
- **Mac:** In Finder press Shift+Command+G, enter `~/.local/state` and press Return.

## Optional command-line setup

From the extracted folder you can use `.\yhfolio.exe` in PowerShell or `./yhfolio` in Terminal in place of `yhfolio`. To run `yhfolio` from any folder, add it to PATH:

### Windows

1. Put the folder containing `yhfolio.exe` at `%LOCALAPPDATA%\Programs\yhfolio`. Create `Programs` under `%LOCALAPPDATA%` if needed.
2. Search Start for **Edit environment variables for your account**. Under **User variables**, select **Path > Edit > New** and add `%LOCALAPPDATA%\Programs\yhfolio`. If there is no user Path, create it with that value. Confirm with **OK**, open a new PowerShell window, and run `yhfolio --version`.

### Mac

1. Put the folder containing the `yhfolio` executable in your home `Applications` folder and name it `yhfolio`. Create `Applications` if necessary.
2. In Terminal (the default zsh shell), run the following. The first line saves the path for new Terminal windows; run it only once.

   ```sh
   printf '\nexport PATH="$HOME/Applications/yhfolio:$PATH"\n' >> "$HOME/.zprofile"
   export PATH="$HOME/Applications/yhfolio:$PATH"
   yhfolio --version
   ```

The version should read `yhfolio 0.1.0`. Windows does not need a separate Visual C++ runtime. Linux is unverified. See [Build from source](commands.md#build-from-source).

## One-line install

Once the packages are published, use `uv tool install yhfolio` with [uv](https://docs.astral.sh/uv/) or `cargo install yhfolio --locked` with Rust. If the package isn't listed yet, use the archive above or run `cargo install --path . --locked` from the source folder. In a new terminal, check `yhfolio --version`.

## Back in the menu

[Record your first trade](../README.md#first-use)

**Made a mistake?** Choose **2. Review, correct or delete an entry**. Type `+` if offered to see older entries. Pick a row to correct its date, quantity or price, or to delete it. For a wrong symbol or side, delete the wrong row and enter it again. There is no one-click undo.

**To compare with your broker**, choose **3**. Enter the quantities your broker shows, and cash only if Yahoo tracks a balance. If Yahoo shows no cash yet, use **6** to record a real deposit or withdrawal first. **4** shows holdings and lets you include sold-out or listed-only symbols. [Broker CSV and optional dividend tax](commands.md#compare-with-your-broker)

## Import a file

Run `yhfolio template trades.csv` to create a blank template that opens in Excel, including Korean Excel. It won't overwrite an existing file. Add your own rows, save it as CSV and preview with `yhfolio add trades.csv --portfolio 1` (use the right number or name). [CSV and JSON formats](commands.md#csv-import) explain broker headers, cash rows and date formats. A bad CSV row blocks the whole file and the error lists its line number.

## Before saving changes

- Every file import and one-line change previews unless you pass `--apply`. Guided entry always asks first. Preview reads Yahoo data but does not write.
- For Korean stocks, try the six-digit code or English company name. Choose the correct ticker, such as `005930.KS` or `247540.KQ`. Enter the listing price; Yahoo converts it for automatic cash balances.
- Future dates are refused. If Yahoo cannot find a ticker, correct it. Only for a delisted holding, type `/keep` at the next symbol prompt. If the lookup service is unavailable, verify the code and price unit yourself before confirming.
- If Yahoo already has a matching trade or cash entry, the menu asks whether to record one more. Press Enter to skip it. For a separate identical entry on the command line, use `--again`. Two identical fills in a file count as two; if Yahoo has just one, the tool plans one more.
- Preview shows current Yahoo cash, not a forecast. With automatic cash on, trades and dividends can change the balance. With it off, only cash entries do.
- If a save stops or you interrupt it with Ctrl-C, compare how many entries were sent and how many were confirmed. Review the portfolio before retrying. If yhfolio can't confirm a save, it won't send the same trade again on its own. Repeating the same import skips existing rows.
- Requests run one at a time. If Yahoo refuses, wait for the time shown instead of retrying from another route.

## Sign-in and other ways to use it

[Remove the saved sign-in](#remove-the-saved-sign-in)

`yhfolio login` normally opens an installed Chrome, Edge or Chromium with its own browser profile. It closes after sign-in and can reuse that profile next time. If the session expires, run `yhfolio login --fresh`. On Windows, close the sign-in window yourself if you interrupt the command.

If the window doesn't work, `yhfolio login --with file --file cookies.txt` imports a Netscape or JSON export from your own signed-in browser. `login --with opencli` is optional for an already connected [OpenCLI](https://github.com/jackwener/opencli) profile; select the connected alias with `--profile`.

The menu and guided entry use `YHFOLIO_LANG`, then `LC_ALL`, `LC_MESSAGES`, `LANG`, then the system display language. The first setting wins. For one run on macOS use `YHFOLIO_LANG=ko yhfolio` (or `en` for English). Command names, options and JSON stay the same. For example in PowerShell, `$env:YHFOLIO_LANG = 'ko'` selects Korean in the current window. Use an interactive Windows Terminal or PowerShell console for Korean text; redirected output is UTF-8.

**Screenshot or pasted broker message:** If you already use an AI assistant, it can extract the trades into a file, show you the preview and apply only after you agree. See [AGENTS.md](../AGENTS.md). yhfolio itself does not read images or call AI. It does not need either one.
