//! yhfolio: read Yahoo portfolios and enter trades. A change needs --apply or an explicit
//! confirmation in guided entry. This CLI reads arguments, calls the library and prints.
#![forbid(unsafe_code)]
mod compare;
mod csv;
mod entry;
mod home;
mod interrupt;
mod mcp;
mod output;

use clap::{Parser, Subcommand};
use output::{Out, Ran, say};
use rust_decimal::Decimal;
use rust_decimal::RoundingStrategy;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    time::Duration,
};
use yhfolio::{
    AssetKind, Broker, Config, CookieSource, DEFAULT_WAIT_SECONDS, Error, Fields, FundAssumption,
    Method, Orders, Paths, Portfolio, PortfolioSettings, Result, RiskOptions, Session, TargetBasis,
};

const ROOT_HELP: &str = "{about-with-newline}
{usage-heading} {usage}

Everyday commands:
  yhfolio             Open the menu in a terminal
  add                 Answer questions or import trades from a file
  buy, sell           Preview one trade
  check               Compare shares and cash with your broker
  login               Sign in to Yahoo Finance
  mcp                 Let an AI app such as Claude use yhfolio

More commands:
  list, show, tx, dividends, export
  risk, rebalance     See benchmark sensitivity or size hypothetical trades
  symbol              Manage remembered fund details locally
  returns, tax        See your return or estimate Korean tax on sales
  deposit, withdraw, template, edit, delete
  create, create-test, drop-test, set, add-symbol, remove-symbol, move
  order, order-portfolios, views, set-view, delete-view
  help COMMAND        Show help for a command

Options:
{options}
";

const MCP_HELP: &str = "Claude Code:
  claude mcp add yhfolio -- yhfolio mcp

Codex:
  codex mcp add yhfolio -- yhfolio mcp

Claude Desktop: Settings > Developer > Edit Config
  {\"mcpServers\": {\"yhfolio\": {\"command\": \"FULL PATH OF yhfolio\", \"args\": [\"mcp\"]}}}

The AI can read portfolios and preview entries. Add --allow-save after mcp to let it save
a preview you agreed to.";

#[derive(Parser)]
#[command(version, about = "Read Yahoo portfolios and enter trades", help_template = ROOT_HELP)]
struct Args {
    /// Whose saved sign-in is used [default: "profile" of config.json, else "default"]
    #[arg(long, global = true)]
    profile: Option<String>,
    /// Print one JSON document, with the warnings and errors in it
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    job: Option<Job>,
}

#[derive(Subcommand)]
enum Job {
    #[command(hide = true)]
    Home,
    /// Enter trades by answering questions, or read entries from a JSON or CSV file
    Add {
        file: Option<String>,
        /// Portfolio ID (required for CSV, optional for guided entry; JSON carries its own ID)
        #[arg(long)]
        portfolio: Option<String>,
        /// CSV header overrides, e.g. date=Trade Date,symbol=Ticker
        #[arg(long, value_name = "MAP")]
        columns: Option<String>,
        /// CSV buy/sell labels, e.g. BUY=Purchase,SELL=Sale
        #[arg(long, value_name = "MAP")]
        types: Option<String>,
        #[arg(long)]
        apply: bool,
        /// Allow a specific old ticker Yahoo no longer lists (repeat for each)
        #[arg(long, value_name = "SYMBOL", requires = "file")]
        allow_delisted: Vec<String>,
        /// Enter at most this many entries
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Preview or enter a single buy
    Buy(entry::TradeArgs),
    /// Preview or enter a single sale
    Sell(entry::TradeArgs),
    /// Preview or enter a cash deposit in the portfolio's currency
    Deposit(entry::CashArgs),
    /// Preview or enter a cash withdrawal in the portfolio's currency
    Withdraw(entry::CashArgs),
    /// Create a blank Excel-friendly CSV, without replacing an existing file
    Template { file: PathBuf },
    /// Sign in to Yahoo Finance
    Login {
        /// opencli, window or file; without it, the profile's last or configured one
        #[arg(long = "with", value_name = "METHOD")]
        with: Option<Method>,
        /// A cookies.txt (Netscape) or JSON cookie export
        #[arg(long)]
        file: Option<PathBuf>,
        /// How long the window waits for the sign-in
        #[arg(long, value_name = "SECONDS", default_value_t = DEFAULT_WAIT_SECONDS)]
        wait: u64,
        /// Forget the window's earlier sign-in and ask again
        #[arg(long)]
        fresh: bool,
    },
    /// Serve these commands to an AI app (Claude, Codex) as an MCP server
    #[command(after_help = MCP_HELP)]
    Mcp {
        /// Also let the AI save entries that were previewed first
        #[arg(long)]
        allow_save: bool,
    },
    /// List the portfolios
    List,
    /// Shares per symbol and cash of one portfolio
    Show { portfolio: String },
    /// Trades, newest first; use --cash for deposits, withdrawals, fees and income
    Tx {
        portfolio: String,
        #[arg(long)]
        symbol: Option<String>,
        /// List cash entries and their IDs instead of trades
        #[arg(long)]
        cash: bool,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Dated dividends of one portfolio
    Dividends { portfolio: String },
    /// What a portfolio returned, beside the same money in an index
    Returns {
        portfolio: String,
        /// Only this calendar year
        #[arg(long)]
        year: Option<i32>,
        /// Yahoo symbol to compare with (default: by what most of the money put in tracks)
        #[arg(long, value_name = "SYMBOL")]
        benchmark: Option<String>,
    },
    /// Estimate Korean tax on foreign-listed shares sold in a year (Korea only)
    Tax {
        /// Every brokerage account to net; accounts not named are missing
        #[arg(required = true)]
        portfolios: Vec<String>,
        /// kr, the only supported country
        #[arg(long)]
        country: Option<String>,
        #[arg(long)]
        year: i32,
        /// Gain (or loss, negative) in won from accounts not named here
        #[arg(
            long,
            value_name = "KRW",
            default_value_t = 0,
            allow_negative_numbers = true
        )]
        other_gain: i64,
    },
    /// See portfolio beta, underlying exposure and the effect of a benchmark drop
    Risk {
        /// Portfolio IDs or names (default: portfolios included in the account total)
        #[arg(value_name = "PORTFOLIO", conflicts_with = "all")]
        portfolios: Vec<String>,
        /// Include every investment portfolio, even those out of the account total
        #[arg(long)]
        all: bool,
        /// Yahoo index symbol (default: ^KS11 for mostly Korean underlyings, otherwise ^GSPC)
        #[arg(long, value_name = "SYMBOL")]
        benchmark: Option<String>,
        /// Replace value plus cash with this amount in the report currency
        #[arg(long)]
        capital: Option<f64>,
        /// Size of the benchmark drop, in percent
        #[arg(long, default_value_t = 10.0)]
        drop: f64,
        /// Include bonds, commodities, currencies, volatility and crypto in beta
        #[arg(long)]
        include_macro: bool,
        /// Use SYMBOL=UNDERLYING, SYMBOL=UNDERLYING*2, SYMBOL=macro, or SYMBOL=beta:1.1 for this report
        #[arg(long)]
        assume: Vec<String>,
        #[arg(long, hide = true, conflicts_with = "assume")]
        assume_json: Option<String>,
    },
    /// Calculate the trades to reach target percentages; never place an order
    Rebalance {
        portfolio: String,
        /// Target value weight, e.g. FERN=20 (repeat --target for more)
        #[arg(long, required = true, num_args = 1.., value_name = "SYMBOL=PERCENT")]
        target: Vec<String>,
        /// Count the fund's multiple: target underlying exposure rather than value weight
        #[arg(long)]
        exposure: bool,
        /// Replace value plus cash with this amount in the portfolio currency
        #[arg(long)]
        capital: Option<f64>,
        /// Allow fractional instead of rounding the trade to whole shares
        #[arg(long)]
        fractional: bool,
        /// Use SYMBOL=UNDERLYING, SYMBOL=UNDERLYING*2, SYMBOL=macro, or SYMBOL=beta:1.1 for this report
        #[arg(long)]
        assume: Vec<String>,
        #[arg(long, hide = true, conflicts_with = "assume")]
        assume_json: Option<String>,
    },
    /// Remember, list, or remove fund details in the local config only
    Symbol {
        #[command(subcommand)]
        job: SymbolJob,
    },
    /// Compare with your broker by answering questions or reading a snapshot file
    Check {
        portfolio: Option<String>,
        #[arg(long)]
        broker: Option<String>,
        #[arg(long)]
        adjust: bool,
        #[arg(long)]
        apply: bool,
    },
    /// List the views and their columns
    Views,
    /// Create a view, or change the view given with --id
    SetView {
        name: String,
        /// Column names as `views` prints them, separated by commas
        columns: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Delete a view that was made by hand
    DeleteView {
        id: String,
        #[arg(long)]
        apply: bool,
    },
    /// Put the given symbols first, in this order; the others keep theirs
    Order {
        portfolio: String,
        #[arg(required = true)]
        symbols: Vec<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Put the given portfolios first, in this order; the others keep theirs
    OrderPortfolios {
        #[arg(required = true)]
        portfolios: Vec<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Save every portfolio with all its transactions and cash entries to a JSON file
    Export { file: String },
    /// Delete one transaction by its id
    Delete {
        portfolio: String,
        id: String,
        #[arg(long)]
        apply: bool,
    },
    /// Change one transaction in place; only the given fields change
    Edit {
        portfolio: String,
        id: String,
        #[command(flatten)]
        fields: FieldArgs,
        #[arg(long)]
        apply: bool,
    },
    /// Add a symbol without a trade
    AddSymbol {
        portfolio: String,
        symbol: String,
        #[arg(long)]
        apply: bool,
    },
    /// Remove a symbol that has no trades
    RemoveSymbol {
        portfolio: String,
        symbol: String,
        #[arg(long)]
        apply: bool,
    },
    /// Move symbols with their trades to another portfolio
    Move {
        from: String,
        to: String,
        #[arg(required = true)]
        symbols: Vec<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Change the name or settings of a portfolio
    Set {
        portfolio: String,
        #[arg(long)]
        name: Option<String>,
        /// Let trades change cash (Yahoo may recalculate the entire history)
        #[arg(long)]
        cash_performance: Option<bool>,
        /// Count the portfolio in the account totals
        #[arg(long)]
        in_total: Option<bool>,
        #[arg(long)]
        apply: bool,
    },
    /// Create a portfolio where trades change cash once cash is tracked (AUTO)
    Create {
        name: String,
        #[arg(long, default_value = "USD")]
        currency: String,
        #[arg(long)]
        apply: bool,
    },
    /// Create an empty test portfolio, left out of the account totals
    CreateTest {
        name: String,
        #[arg(long)]
        apply: bool,
    },
    /// Drop a test portfolio
    DropTest {
        portfolio: String,
        #[arg(long)]
        apply: bool,
    },
}

#[derive(clap::Args)]
#[group(required = true, multiple = true)]
struct FieldArgs {
    #[arg(long = "type")]
    kind: Option<String>,
    /// YYYYMMDD
    #[arg(long)]
    date: Option<String>,
    /// Shares, or the amount of a cash entry
    #[arg(long)]
    quantity: Option<f64>,
    #[arg(long)]
    price: Option<f64>,
    #[arg(long)]
    commission: Option<f64>,
    #[arg(long)]
    note: Option<String>,
}

#[derive(Subcommand)]
enum SymbolJob {
    /// Remember the supplied fields; leave other settings unchanged
    Set {
        symbol: String,
        #[arg(long)]
        underlying: Option<String>,
        #[arg(long, allow_negative_numbers = true)]
        multiple: Option<f64>,
        #[arg(long)]
        kind: Option<AssetKind>,
        #[arg(long, allow_negative_numbers = true)]
        beta: Option<f64>,
    },
    /// List saved symbol settings
    List,
    /// Remove one saved symbol entry
    Remove { symbol: String },
}

impl Job {
    fn name(&self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Login { .. } => "login",
            Self::Mcp { .. } => "mcp",
            Self::List => "list",
            Self::Show { .. } => "show",
            Self::Tx { .. } => "tx",
            Self::Dividends { .. } => "dividends",
            Self::Returns { .. } => "returns",
            Self::Tax { .. } => "tax",
            Self::Risk { .. } => "risk",
            Self::Rebalance { .. } => "rebalance",
            Self::Symbol { .. } => "symbol",
            Self::Check { .. } => "check",
            Self::Views => "views",
            Self::SetView { .. } => "set-view",
            Self::DeleteView { .. } => "delete-view",
            Self::Order { .. } => "order",
            Self::OrderPortfolios { .. } => "order-portfolios",
            Self::Export { .. } => "export",
            Self::Add { .. } => "add",
            Self::Buy(_) => "buy",
            Self::Sell(_) => "sell",
            Self::Deposit(_) => "deposit",
            Self::Withdraw(_) => "withdraw",
            Self::Template { .. } => "template",
            Self::Delete { .. } => "delete",
            Self::Edit { .. } => "edit",
            Self::AddSymbol { .. } => "add-symbol",
            Self::RemoveSymbol { .. } => "remove-symbol",
            Self::Move { .. } => "move",
            Self::Set { .. } => "set",
            Self::Create { .. } => "create",
            Self::CreateTest { .. } => "create-test",
            Self::DropTest { .. } => "drop-test",
        }
    }

    /// For a command that can change Yahoo: whether it was told to.
    fn apply(&self) -> Option<bool> {
        match self {
            Self::Home
            | Self::Login { .. }
            | Self::Mcp { .. }
            | Self::List
            | Self::Show { .. }
            | Self::Tx { .. }
            | Self::Dividends { .. }
            | Self::Returns { .. }
            | Self::Tax { .. }
            | Self::Risk { .. }
            | Self::Rebalance { .. }
            | Self::Symbol { .. }
            | Self::Views
            | Self::Export { .. }
            | Self::Template { .. } => None,
            Self::Buy(args) | Self::Sell(args) => Some(args.options.apply),
            Self::Deposit(args) | Self::Withdraw(args) => Some(args.options.apply),
            Self::Check { apply, .. }
            | Self::SetView { apply, .. }
            | Self::DeleteView { apply, .. }
            | Self::Order { apply, .. }
            | Self::OrderPortfolios { apply, .. }
            | Self::Add { apply, .. }
            | Self::Delete { apply, .. }
            | Self::Edit { apply, .. }
            | Self::AddSymbol { apply, .. }
            | Self::RemoveSymbol { apply, .. }
            | Self::Move { apply, .. }
            | Self::Set { apply, .. }
            | Self::Create { apply, .. }
            | Self::CreateTest { apply, .. }
            | Self::DropTest { apply, .. } => Some(*apply),
        }
    }
}

/// A debug build can be pointed at a stub on this computer; a release build always means Yahoo.
fn stub() -> Option<String> {
    if cfg!(debug_assertions) {
        std::env::var("YHFOLIO_STUB").ok()
    } else {
        None
    }
}

/// What the command line's words would be said with.
fn verb<'a>(apply: bool, done: &'a str, preview: &'a str) -> &'a str {
    if apply { done } else { preview }
}

fn money(value: Decimal) -> String {
    format!(
        "{:.2}",
        value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
    )
}

#[allow(clippy::too_many_arguments)]
fn sign_in(
    paths: &Paths,
    config: &Config,
    profile: &str,
    with: Option<Method>,
    file: Option<&Path>,
    wait: u64,
    fresh: bool,
    out: &mut Out,
    lang: entry::Lang,
) -> Result<()> {
    let mut source = yhfolio::cookie_source(paths, config, profile, with, file)?;
    match &mut source {
        CookieSource::Window(window) => {
            window.wait = Duration::from_secs(wait);
            window.fresh = fresh;
        }
        _ if fresh => return Err("--fresh only goes with the window method".into()),
        _ => {}
    }
    let quiet = out.json;
    let report = yhfolio::login_checked(
        paths,
        config,
        profile,
        &mut source,
        stub().as_deref(),
        &mut |note| {
            if !quiet {
                match lang {
                    entry::Lang::En => eprintln!("{note}"),
                    entry::Lang::Ko => eprintln!(
                        "열린 브라우저 창에서 야후에 로그인하세요. 로그인이 끝나면 창을 닫아도 됩니다. 최대 {wait}초 기다립니다."
                    ),
                }
            }
        },
    )?;
    match lang {
        entry::Lang::En => say!(
            out,
            "signed in to Yahoo; saved for the profile {}",
            report.profile
        ),
        entry::Lang::Ko => say!(out, "야후 로그인 상태를 저장했습니다."),
    }
    out.data("login", report);
    Ok(())
}

/// Name and switches of a portfolio, as `set` shows them.
fn state(p: &Portfolio) -> String {
    format!(
        "{} cash performance {} in total {}",
        p.raw["pfName"],
        p.raw["cashPerformanceSettings"]["mode"],
        p.raw["includeInTotalCalculation"]
    )
}

fn check(
    session: &mut Session,
    portfolio: &str,
    broker_file: &str,
    adjust: bool,
    apply: bool,
    out: &mut Out,
) -> Result<()> {
    let broker = Broker::parse(&std::fs::read_to_string(broker_file)?)?;
    let plan = session.check(portfolio, &broker)?;
    out.data("plan", &plan);
    out.data("would_enter", plan.entries(adjust));
    out.warn_all(&plan.warnings);
    let report = &plan.report;
    let tax_since = &plan.tax_since;
    say!(
        out,
        "portfolio {portfolio} {}  dividend_tax_since {tax_since}  rate {}",
        plan.portfolio.raw["pfName"],
        plan.tax_rate
    );
    if report.share_diffs.is_empty() {
        say!(out, "share differences: none");
    } else {
        say!(out, "share differences:");
        for d in &report.share_diffs {
            say!(
                out,
                "  {}: Yahoo {}, broker {} (diff {})",
                d.symbol,
                d.yahoo.normalize(),
                d.broker.normalize(),
                (d.yahoo - d.broker).normalize()
            );
        }
    }

    if !report.unlisted.is_empty() {
        say!(
            out,
            "held in Yahoo, not in the broker file (add them, with 0 if sold):"
        );
        for held in &report.unlisted {
            say!(out, "  {}: Yahoo {}", held.symbol, held.shares.normalize());
        }
    }

    say!(out, "dividends since {tax_since}:");
    if report.dividends_since.is_empty() {
        say!(out, "  none");
    } else {
        for item in &report.dividends_since {
            say!(
                out,
                "  {}  {}  shares {}  per_share {}  gross {}  tax {}  {}",
                item.dividend.ex_date,
                item.dividend.symbol,
                item.dividend.shares.normalize(),
                item.dividend.per_share.round_dp(6).normalize(),
                money(item.dividend.gross),
                money(item.tax),
                if item.already_entered {
                    "entered"
                } else {
                    "missing"
                }
            );
        }
    }

    say!(
        out,
        "missing tax entries: {} (total {})",
        report.missing_taxes.len(),
        money(report.missing_tax_total)
    );
    for c in &report.tax_entries {
        say!(
            out,
            "  {} {} FEE {:.2} {}  {}",
            verb(apply, "enter", "would enter"),
            c.date,
            c.amount,
            c.currency,
            c.note
        );
    }

    out.warn_all(&report.unpaid_warnings);
    say!(
        out,
        "unpaid dividends: {} (gross {}, tax {}, net {})",
        report.unpaid.len(),
        money(report.unpaid_gross_total),
        money(report.unpaid_tax_total),
        money(report.unpaid_net_total),
    );
    for u in &report.unpaid {
        say!(
            out,
            "  {}  {}  gross {}  tax {}  net {}",
            u.ex_date,
            u.symbol,
            money(u.gross),
            money(u.tax),
            money(u.net),
        );
    }

    say!(
        out,
        "cash: Yahoo {} - missing tax {} - unpaid net {} - broker {} = remainder {}",
        money(report.yahoo_cash),
        money(report.missing_tax_total),
        money(report.unpaid_net_total),
        money(report.broker_cash),
        money(report.remainder),
    );

    if adjust {
        match &report.adjust_entry {
            Some(adj) => say!(
                out,
                "{} {} {} {:.2} {}  {}",
                verb(apply, "enter", "would enter"),
                adj.date,
                adj.kind,
                adj.amount,
                adj.currency,
                adj.note
            ),
            None => say!(out, "adjustment: none (remainder is 0.00)"),
        }
    }

    if apply {
        let entered = session.apply_check(plan, adjust)?;
        if entered.is_empty() {
            say!(out, "nothing to enter");
        } else {
            say!(out, "read back: entered {} cash row(s)", entered.len());
            if !out.json {
                entry::Lang::En.cash_after_save(session, portfolio)?;
            }
        }
        out.data("read_back", entered);
    }
    Ok(())
}

enum AddMode<'a> {
    Direct {
        apply: bool,
        allow_delisted: &'a [String],
    },
    Single {
        options: &'a entry::Options,
        allow_delisted: &'a [String],
        quote: Option<entry::Checked>,
    },
    Confirm(
        &'a mut dyn FnMut(Option<&yhfolio::Transaction>) -> Result<bool>,
        &'a BTreeMap<String, entry::Checked>,
    ),
}

fn add(
    session: &mut Session,
    orders: &Orders,
    mut mode: AddMode<'_>,
    limit: Option<usize>,
    out: &mut Out,
    lang: entry::Lang,
) -> Result<()> {
    // Hand-entered trades already used the exchange's calendar. Files and
    // cash retain the existing computer-date cutoff.
    let today = entry::today();
    if orders.cash.iter().any(|c| c.date > today)
        || (matches!(mode, AddMode::Direct { .. }) && orders.trades.iter().any(|t| t.date > today))
    {
        return Err("An entry date is after today. Use the date shown on your broker's trade or cash record.".into());
    }
    let (plan, applying) = match &mut mode {
        AddMode::Confirm(ask, _) => (
            session.plan_add_with_repeats(orders, limit, |row| ask(Some(row)))?,
            false,
        ),
        AddMode::Single { options, .. } => {
            let plan = session.plan_add_with_repeats(orders, limit, |_| {
                if options.again {
                    out.warn("--again: a matching entry exists. Each --apply adds one more.");
                } else {
                    say!(
                        out,
                        "For a separate identical entry, preview again with --again."
                    );
                }
                Ok(options.again)
            })?;
            (plan, options.apply)
        }
        AddMode::Direct { apply, .. } => (session.plan_add(orders, limit)?, *apply),
    };
    let watch = plan.portfolio.is_watchlist();
    let pending = !plan.trades.is_empty() || !plan.cash.is_empty();
    let to_show: BTreeSet<_> = plan
        .trades
        .iter()
        .map(|planned| &planned.trade.symbol)
        .collect();
    // A limit never excuses bad input, even for a symbol that won't be written in this batch.
    let symbols: BTreeSet<_> = orders.trades.iter().map(|trade| &trade.symbol).collect();
    let mut quotes = BTreeMap::new();
    for symbol in symbols {
        let checked = match &mode {
            AddMode::Confirm(_, seen) => seen.get(symbol).cloned().ok_or("Missing symbol check")?,
            AddMode::Direct { allow_delisted, .. } | AddMode::Single { allow_delisted, .. } => {
                let checked = match &mode {
                    AddMode::Single {
                        quote: Some(quote), ..
                    } => quote.clone(),
                    _ => entry::checked_quote(session, symbol)?,
                };
                if let entry::Checked::NotFound(hits) = &checked
                    && (!csv::valid_symbol(symbol)
                        || !allow_delisted
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(symbol)))
                {
                    let message = if !hits.is_empty() {
                        let mut message = format!("Choose a ticker for {symbol} and try again:");
                        for (ticker, name) in hits {
                            message.push_str(&format!(
                                "\n  {}  {}",
                                ticker.escape_debug(),
                                name.escape_debug()
                            ));
                        }
                        message
                    } else if csv::valid_symbol(symbol) {
                        format!(
                            "Yahoo did not find {symbol}. Check the exchange suffix. For a delisted holding only, add --allow-delisted {symbol}."
                        )
                    } else {
                        format!("Yahoo did not find {symbol}. Try the exchange-qualified ticker.")
                    };
                    return Err(message.into());
                }
                checked
            }
        };
        if !to_show.contains(symbol) {
            continue;
        }
        match checked {
            entry::Checked::Quoted(quote) => {
                if let Some(message) = lang.quote_warning(symbol, quote.currency.as_deref(), plan.portfolio.currency.as_deref().unwrap_or("?")) {
                    if out.json { out.warn(&message); } else { say!(out, "{message}"); }
                }
                quotes.insert(symbol.clone(), quote);
            }
            entry::Checked::NotFound(_) => match lang {
                entry::Lang::En => out.warn(&format!("Yahoo did not find {symbol}. Keeping it as a delisted holding.")),
                entry::Lang::Ko => eprintln!("주의: 야후에서 찾지 못한 {symbol}을 상장폐지 종목으로 기록합니다."),
            },
            entry::Checked::Unavailable => match lang {
                entry::Lang::En => out.warn(&format!("Could not check {symbol} on Yahoo Finance. Verify the code and price unit before saving.")),
                entry::Lang::Ko => eprintln!("주의: 야후에서 {symbol}을 확인하지 못했습니다. 저장 전에 종목 코드와 가격 단위를 확인하세요."),
            },
        }
    }
    out.data("plan", &plan);
    if !out.json {
        lang.preview(
            out,
            &plan,
            applying && !watch,
            matches!(mode, AddMode::Confirm(..)),
            &quotes,
        );
    } else if watch {
        out.warn("This is a watch list, not a trade portfolio.");
    }
    if matches!(lang, entry::Lang::Ko) {
        entry::korean_warnings(&plan);
    } else {
        out.warn_all(&plan.warnings);
    }
    if watch && applying && pending {
        if !entry::can_prompt(out.json) {
            return Err("This is a watch list. Use an interactive terminal to preview and confirm before writing.".into());
        }
        let mut ask = entry::Dialogue::new(std::io::stdin().lock(), std::io::stdout(), lang);
        if !ask.enter()? {
            say!(out, "{}", lang.finished(0));
            return Ok(());
        }
    }
    let lines = |out: &Out, expect: &[yhfolio::Expectation], apply: bool| {
        for e in expect {
            say!(
                out,
                "{}: Yahoo {}{}, broker {}{}",
                e.symbol,
                e.yahoo,
                verb(apply, "", " after this entry"),
                e.broker,
                if e.same { "" } else { "  DIFFERENT" }
            );
        }
    };
    if !applying {
        lines(out, &plan.expect_after, false);
        if let AddMode::Confirm(enter, _) = mode {
            if !pending || !enter(None)? {
                say!(out, "{}", lang.finished(0));
                return Ok(());
            }
        } else {
            if pending && matches!(mode, AddMode::Single { .. }) {
                say!(
                    out,
                    "To save a new entry, run the same command with --apply."
                );
            }
            return Ok(());
        }
    }
    let currency = plan.portfolio.currency.clone();
    let opening = plan.cash_now.zip(currency.as_deref()).filter(|_| {
        plan.portfolio.cash_performance.as_deref() == Some("AUTO")
            && plan.portfolio.cash_currency() == currency.as_deref()
    });
    let interactive_save = pending && entry::can_prompt(out.json);
    if interactive_save {
        lang.saving();
    }
    let (added, differ) = match session.apply_add_with_progress(plan, |index, total| {
        if interactive_save && total > 1 {
            match lang {
                entry::Lang::En => println!("Saving entry {index} of {total}…"),
                entry::Lang::Ko => println!("{total}건 중 {index}번째 내역을 저장하는 중입니다."),
            }
        }
    }) {
        Ok(added) => (added, None),
        Err(Error::SharesDiffer(added)) => ((*added).clone(), Some(Error::SharesDiffer(added))),
        Err(error) => return Err(error),
    };
    say!(
        out,
        "{}",
        lang.finished(added.trades.len() + added.cash.len())
    );
    if pending && !out.json {
        for row in &added.trades {
            let trade = &row.trade;
            let fee = trade.commission.map_or_else(
                || "-".to_owned(),
                |fee| entry::money(fee, currency.as_deref().unwrap_or("?")),
            );
            let note =
                entry::shown_note(&trade.note).map_or_else(|| "-".to_owned(), |v| format!("{v:?}"));
            say!(
                out,
                "{} · {}: {fee} · {}: {note}",
                trade.symbol,
                lang.text("Fee", "수수료"),
                lang.text("Note", "메모")
            );
        }
        for entry in &added.cash {
            if let Some(note) = entry::shown_note(&entry.note) {
                say!(
                    out,
                    "{} · {}: {note:?}",
                    lang.kind(&entry.kind),
                    lang.text("Note", "메모")
                );
            }
        }
        let refreshed;
        let after = if let Some(portfolio) = &added.cash_read_back {
            lang.show_saved_cash(portfolio);
            portfolio
        } else {
            refreshed = lang.cash_after_save(session, &orders.portfolio)?;
            &refreshed
        };
        if compare::unexplained_cash(opening, after, &added, &quotes)
            .is_some_and(|gap| gap.abs() > Decimal::new(1, 2))
        {
            let sale = added.trades.iter().any(|row| row.trade.kind == "SELL");
            say!(out, "{}", lang.dividend_reminder(sale));
        }
    }
    lines(out, &added.expect, true);
    out.data("read_back", added);
    differ.map_or(Ok(()), Err)
}

fn require_stable_id(id: &str, apply: bool) -> Result<()> {
    if apply
        && id
            .rsplit_once("_lot_")
            .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("Yahoo can reassign this numbered ID. Run yhfolio, choose 2 (Review), and select the current entry by number.".into());
    }
    Ok(())
}

/// A portfolio's recorded trades, and the records the report cannot use.
fn report_trades(
    session: &mut Session,
    id: &str,
) -> Result<(Vec<yhfolio::returns::Trade>, Vec<String>)> {
    let (mut trades, mut unreadable) = (Vec::new(), Vec::new());
    for row in session.transactions(id)? {
        match yhfolio::returns::Trade::new(
            row.date.as_deref(),
            row.kind.as_deref(),
            row.symbol.as_deref(),
            row.quantity,
            row.price,
            row.commission,
        ) {
            Ok(trade) => trades.push(trade),
            Err(why) => unreadable.push(why),
        }
    }
    Ok((trades, unreadable))
}

fn returns_report(
    session: &mut Session,
    id: &str,
    year: Option<i32>,
    benchmark: Option<&str>,
) -> Result<yhfolio::returns::Report> {
    use yhfolio::returns::{Cash, Input, report};
    let portfolio = session.portfolio(id)?;
    let currency = portfolio.currency.clone().unwrap_or_else(|| "USD".into());
    let (trades, mut unreadable) = report_trades(session, id)?;
    let mut cash = Vec::new();
    for row in Session::cash_from_snapshot(&portfolio)? {
        match Cash::new(
            row.date.as_deref(),
            row.kind.as_deref(),
            row.quantity,
            row.currency.as_deref().unwrap_or(&currency),
        ) {
            Ok(entry) => cash.push(entry),
            Err(why) => unreadable.push(why),
        }
    }
    let mut input = Input {
        benchmark: None,
        tracks: Default::default(),
        balance: portfolio.cash.map(|amount| {
            (
                amount,
                portfolio.cash_currency().unwrap_or(&currency).to_owned(),
            )
        }),
        trades_move_cash: portfolio.cash_performance.as_deref() == Some("AUTO"),
        today: chrono::Local::now().date_naive(),
        currency,
        trades,
        cash,
        year,
        unreadable,
    };
    session.compare_with(&mut input, benchmark)?;
    let quotes = input.market_batched(|symbols| session.histories(symbols, input.first_day()))?;
    Ok(report(&input, &quotes))
}

fn tax_report(
    session: &mut Session,
    portfolios: &[String],
    year: i32,
    other_gain: i64,
    json: bool,
) -> Result<yhfolio::tax::Report> {
    use yhfolio::tax::{Account, Input, estimate};
    let mut input = Input {
        year,
        accounts: Vec::new(),
        other_gain,
        unreadable: Vec::new(),
    };
    let all = entry::portfolios(session)?;
    let mut seen = BTreeSet::new();
    for selector in portfolios {
        let id = entry::target_from(&all, selector, json)?;
        // Account selection by name or ID must not count the same sales twice.
        if !seen.insert(id.clone()) {
            continue;
        }
        let name = all
            .iter()
            .find(|p| p.id == id)
            .ok_or_else(|| format!("No portfolio with ID {id}"))?
            .name
            .clone();
        let (trades, unreadable) = report_trades(session, &id)?;
        input
            .unreadable
            .extend(unreadable.into_iter().map(|why| format!("{name}: {why}")));
        input.accounts.push(Account { name, trades });
    }
    let Some(first) = input.first_day() else {
        return Ok(estimate(&input, &Default::default()));
    };
    let quotes = input.market_batched(|symbols| session.histories(symbols, first))?;
    Ok(estimate(&input, &quotes))
}

fn run(
    args: &Args,
    out: &mut Out,
    session: &mut Option<Session>,
    profile: &mut Option<String>,
    menu_lang: Option<entry::Lang>,
) -> Result<()> {
    let job = args.job.as_ref().unwrap_or(&Job::Home);
    if let Job::Template { file } = job {
        entry::template(file)?;
        out.data("file", file);
        say!(
            out,
            "Created {}. Fill in your own entries below the header.",
            file.display()
        );
        return Ok(());
    }
    if let Job::Tax { country, .. } = job {
        yhfolio::tax::korea_only(country.as_deref())?;
    }
    if let Job::Mcp { allow_save } = job {
        return mcp::serve(args.profile.clone(), *allow_save);
    }
    if let Job::Add {
        file: None,
        columns,
        types,
        limit,
        apply,
        ..
    } = job
    {
        if !entry::can_prompt(args.json) {
            return Err(
                "guided add needs a terminal and no --json; give a file or use buy or sell".into(),
            );
        }
        if columns.is_some() || types.is_some() || limit.is_some() || *apply {
            return Err("guided add previews the whole batch and asks before writing; omit --columns, --types, --limit and --apply".into());
        }
    }
    let paths = Paths::from_env()?;
    if let Job::Symbol { job } = job {
        let config = match job {
            SymbolJob::Set {
                symbol,
                underlying,
                multiple,
                kind,
                beta,
            } => {
                let config = Config::update_symbol(
                    &paths,
                    symbol,
                    Some(&FundAssumption {
                        underlying: underlying.clone(),
                        multiple: *multiple,
                        kind: *kind,
                        beta: *beta,
                    }),
                )?;
                say!(
                    out,
                    "{}: remembered in local config.json, not Yahoo.",
                    symbol
                );
                config
            }
            SymbolJob::List => {
                let config = Config::load(&paths)?;
                if config.symbols.is_empty() {
                    say!(out, "No saved symbol settings.");
                }
                for (ticker, settings) in &config.symbols {
                    say!(out, "{ticker}: {}", serde_json::to_string(settings)?);
                }
                config
            }
            SymbolJob::Remove { symbol } => {
                let config = Config::update_symbol(&paths, symbol, None)?;
                say!(out, "{}: no longer saved in local config.json.", symbol);
                config
            }
        };
        out.data("symbols", config.symbols);
        return Ok(());
    }
    let config = Config::load(&paths)?;
    let name = args
        .profile
        .clone()
        .unwrap_or_else(|| config.profile().to_owned());
    *profile = Some(name.clone());
    if matches!(job, Job::Home) {
        if !entry::can_prompt(args.json) {
            return Err("The menu needs an interactive terminal. Use yhfolio --help to choose a command for a script.".into());
        }
        return home::run(
            &paths,
            &config,
            &name,
            stub().as_deref(),
            out,
            menu_lang.unwrap_or(entry::Lang::En),
        );
    }
    if let Job::Login {
        with,
        file,
        wait,
        fresh,
    } = job
    {
        return sign_in(
            &paths,
            &config,
            &name,
            *with,
            file.as_deref(),
            *wait,
            *fresh,
            out,
            entry::Lang::En,
        );
    }
    // Validate the whole CSV before opening a session, even with --limit or --apply.
    let csv = match job {
        Job::Add {
            file: Some(file),
            portfolio,
            columns,
            types,
            ..
        } => {
            let is_csv = Path::new(file)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"));
            if is_csv {
                let id = portfolio
                    .as_deref()
                    .filter(|id| !id.trim().is_empty())
                    .ok_or("CSV input requires --portfolio ID (see list)")?;
                Some(csv::orders(
                    &std::fs::read(file).map_err(|e| format!("Can't read {file:?} ({e}). Check the path and close the file in Excel if it is open."))?,
                    id,
                    columns.as_deref(),
                    types.as_deref(),
                )?)
            } else if portfolio.is_some() || columns.is_some() || types.is_some() {
                return Err("--portfolio, --columns and --types are only for .csv files".into());
            } else {
                None
            }
        }
        _ => None,
    };
    let session = session.insert(Session::open_at(&paths, &config, &name, stub().as_deref())?);
    if job.apply().is_some() {
        let lang = if matches!(job, Job::Add { file: None, .. }) {
            entry::Lang::detect()
        } else {
            entry::Lang::En
        };
        interrupt::Interrupt::install(lang, args.json, job.name(), &name, job.apply())?
            .attach(session);
    }
    match job {
        Job::Home
        | Job::Login { .. }
        | Job::Mcp { .. }
        | Job::Template { .. }
        | Job::Symbol { .. } => {}
        Job::Returns {
            portfolio,
            year,
            benchmark,
        } => {
            let id = entry::target(session, Some(portfolio), out.json)?;
            out.returns(returns_report(session, &id, *year, benchmark.as_deref())?);
        }
        Job::Tax {
            portfolios,
            year,
            other_gain,
            ..
        } => {
            out.tax(tax_report(
                session,
                portfolios,
                *year,
                *other_gain,
                out.json,
            )?);
        }
        Job::Risk {
            portfolios,
            all,
            benchmark,
            capital,
            drop,
            include_macro,
            assume,
            assume_json,
        } => {
            let assumptions = FundAssumption::from_flags(assume, assume_json.as_deref())?;
            out.risk(session.risk_with_assumptions(
                RiskOptions {
                    portfolios,
                    all: *all,
                    benchmark: benchmark.as_deref(),
                    capital: *capital,
                    drop_percent: Some(*drop),
                    include_macro: *include_macro,
                },
                &assumptions,
            )?);
        }
        Job::Rebalance {
            portfolio,
            target,
            capital,
            fractional,
            exposure,
            assume,
            assume_json,
        } => {
            let basis = if *exposure {
                TargetBasis::Exposure
            } else {
                TargetBasis::ValueWeight
            };
            let assumptions = FundAssumption::from_flags(assume, assume_json.as_deref())?;
            out.rebalance(session.rebalance_with_assumptions(
                portfolio,
                target,
                *capital,
                *fractional,
                basis,
                &assumptions,
            )?);
        }
        Job::List => {
            let all = entry::portfolios(session)?;
            for p in &all {
                say!(
                    out,
                    "{}  {}  {} symbols  cash {} {}",
                    p.id,
                    p.name,
                    p.positions.len(),
                    p.raw["cashPosition"],
                    p.currency.as_deref().unwrap_or("?")
                );
            }
            out.data("portfolios", all);
        }
        Job::Show { portfolio } => {
            let id = entry::target(session, Some(portfolio), out.json)?;
            let found = session.holdings(&id)?;
            say!(
                out,
                "{} cash {}",
                found.portfolio.raw["pfName"],
                found.portfolio.raw["cashPosition"]
            );
            for h in &found.holdings {
                say!(out, "{}  {}", h.symbol, h.shares);
            }
            out.data("portfolio", found.portfolio);
            out.data("holdings", found.holdings);
        }
        Job::Tx {
            portfolio,
            symbol,
            cash,
            limit,
        } => {
            let id = entry::target(session, Some(portfolio), out.json)?;
            let mut rows = if *cash {
                session.cash_entries(&id)?
            } else {
                session.transactions(&id)?
            };
            rows.retain(|t| symbol.is_none() || t.symbol == *symbol);
            rows.sort_by(|a, b| b.date.cmp(&a.date));
            if rows.len() > *limit {
                say!(
                    out,
                    "newest {limit} of {} entries (--limit N shows more)",
                    rows.len()
                );
            } else {
                say!(out, "{} entries", rows.len());
            }
            out.data("total", rows.len());
            rows.truncate(*limit);
            for t in &rows {
                say!(out, "{}", t.line());
            }
            out.data("entries", rows);
        }
        Job::Dividends { portfolio } => {
            let id = entry::target(session, Some(portfolio), out.json)?;
            let found = session.dividends(&id)?;
            out.warn_all(&found.warnings);
            if found.dividends.is_empty() {
                say!(out, "no dividends");
            } else {
                for d in &found.dividends {
                    say!(
                        out,
                        "{}  {}  shares {}  per_share {}  gross {}",
                        d.ex_date,
                        d.symbol,
                        d.shares.normalize(),
                        d.per_share.round_dp(6).normalize(),
                        money(d.gross),
                    );
                }
                say!(out, "total gross {}", money(found.total_gross));
            }
            out.data("dividends", &found.dividends);
            out.data("total_gross", money(found.total_gross));
        }
        Job::Check {
            portfolio,
            broker,
            adjust,
            apply,
        } => {
            let legacy = broker.as_deref().is_some_and(|file| {
                !Path::new(file)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("csv"))
            });
            if !legacy && (*adjust || *apply) {
                return Err("Basic comparison is read-only. Tax and cash adjustments need a JSON broker snapshot and account tax settings.".into());
            }
            if broker.is_none() && !entry::can_prompt(out.json) {
                return Err("Run yhfolio check at a terminal or give --broker balances.csv for a read-only comparison.".into());
            }
            let id = entry::target(session, portfolio.as_deref(), out.json)?;
            if let Some(file) = broker.as_deref().filter(|_| legacy) {
                check(session, &id, file, *adjust, *apply, out)?;
            } else {
                compare::run(
                    session,
                    &id,
                    broker.as_deref().map(Path::new),
                    out,
                    entry::Lang::En,
                    false,
                )?;
            }
        }
        Job::Views => {
            let views = session.views()?;
            for v in &views {
                say!(out, "{}", v.line());
            }
            out.data("views", views);
        }
        Job::SetView {
            name,
            columns,
            id,
            apply,
        } => {
            let plan = session.plan_view(name, columns, id.as_deref())?;
            out.data("plan", &plan);
            if let Some(now) = &plan.now {
                say!(out, "now      {}", now.line());
            }
            say!(out, "{} {name}  {columns}", verb(*apply, "set", "would be"));
            if *apply {
                let made = session.apply_view(plan)?;
                say!(out, "read back: {}", made.line());
                out.data("read_back", made);
            }
        }
        Job::DeleteView { id, apply } => {
            let plan = session.plan_delete_view(id)?;
            out.data("plan", &plan);
            say!(
                out,
                "{} {}",
                verb(*apply, "delete", "would delete"),
                plan.view.line()
            );
            if *apply {
                session.apply_delete_view(plan)?;
                say!(out, "read back: gone");
                out.data("read_back", "gone");
            }
        }
        Job::Order {
            portfolio,
            symbols,
            apply,
        } => {
            let plan = session.plan_order(portfolio, symbols)?;
            out.data("plan", &plan);
            say!(out, "now      {}", plan.now.join(" "));
            let wanted = plan.wanted.clone();
            say!(
                out,
                "{} {}",
                verb(*apply, "set     ", "would be"),
                wanted.join(" ")
            );
            if *apply {
                session.apply_order(plan)?;
                say!(out, "read back: ordered");
                out.data("read_back", wanted);
            }
        }
        Job::OrderPortfolios { portfolios, apply } => {
            let plan = session.plan_order_portfolios(portfolios)?;
            out.data("plan", &plan);
            say!(out, "now      {}", plan.now.join(" "));
            let wanted = plan.wanted.clone();
            say!(
                out,
                "{} {}",
                verb(*apply, "set     ", "would be"),
                wanted.join(" ")
            );
            if *apply {
                session.apply_order_portfolios(plan)?;
                say!(out, "read back: ordered");
                out.data("read_back", wanted);
            }
        }
        Job::Export { file } => {
            let all = session.export()?;
            yhfolio::save_private(file.as_ref(), &serde_json::to_string_pretty(&all)?)?;
            say!(out, "saved {} portfolios to {file}", all.len());
            out.data("file", file);
            out.data("portfolios", all.len());
        }
        Job::Add {
            file,
            portfolio,
            apply,
            limit,
            allow_delisted,
            ..
        } => {
            let lang = if file.is_none() {
                entry::Lang::detect()
            } else {
                entry::Lang::En
            };
            if let Some(mut orders) = csv {
                orders.portfolio = entry::target(session, Some(&orders.portfolio), out.json)?;
                entry::fill_cash_currency(session, &mut orders)?;
                add(
                    session,
                    &orders,
                    AddMode::Direct {
                        apply: *apply,
                        allow_delisted,
                    },
                    *limit,
                    out,
                    lang,
                )?;
            } else if let Some(file) = file {
                let orders: Orders = serde_json::from_str(&std::fs::read_to_string(file)?)?;
                add(
                    session,
                    &orders,
                    AddMode::Direct {
                        apply: *apply,
                        allow_delisted,
                    },
                    *limit,
                    out,
                    lang,
                )?;
            } else {
                entry::guided(session, portfolio.as_deref(), lang, out)?;
            }
        }
        Job::Buy(trade) | Job::Sell(trade) => {
            let kind = if matches!(job, Job::Buy(_)) {
                "BUY"
            } else {
                "SELL"
            };
            let lang = entry::Lang::En;
            entry::single(
                session,
                &trade.options,
                &trade.allow_delisted,
                vec![trade.trade(kind)?],
                vec![],
                out,
                lang,
            )?;
        }
        Job::Deposit(cash) | Job::Withdraw(cash) => {
            let kind = if matches!(job, Job::Deposit(_)) {
                "DEPOSIT"
            } else {
                "WITHDRAWAL"
            };
            let lang = entry::Lang::En;
            entry::single(
                session,
                &cash.options,
                &[],
                vec![],
                vec![cash.cash(kind)?],
                out,
                lang,
            )?;
        }
        Job::Delete {
            portfolio,
            id,
            apply,
        } => {
            require_stable_id(id, *apply)?;
            let plan = session.plan_delete(portfolio, id)?;
            out.data("plan", &plan);
            say!(
                out,
                "{} {}",
                verb(*apply, "delete", "would delete"),
                plan.entry.line()
            );
            if *apply {
                session.apply_delete(plan)?;
                say!(out, "read back: gone");
                if !out.json {
                    entry::Lang::En.cash_after_save(session, portfolio)?;
                }
                out.data("read_back", "gone");
            }
        }
        Job::Edit {
            portfolio,
            id,
            fields,
            apply,
        } => {
            require_stable_id(id, *apply)?;
            let date = fields
                .date
                .as_deref()
                .map(|text| {
                    csv::date(text)
                        .filter(|date| *date <= entry::today())
                        .ok_or("Use a valid date no later than today, for example 2026-12-15.")
                })
                .transpose()?;
            let new = Fields {
                kind: fields.kind.clone(),
                date,
                quantity: fields.quantity,
                price: fields.price,
                commission: fields.commission,
                note: fields.note.clone(),
            };
            let plan = session.plan_edit(portfolio, id, &new)?;
            out.data("plan", &plan);
            say!(out, "now     {}", plan.before.line());
            say!(
                out,
                "{} {}",
                verb(*apply, "change ", "would be"),
                plan.after.line()
            );
            out.warn_all(&plan.warnings);
            if *apply {
                let changed = session.apply_edit(plan)?;
                say!(out, "read back: changed");
                if !out.json {
                    entry::Lang::En.cash_after_save(session, portfolio)?;
                }
                out.data("read_back", changed);
            }
        }
        Job::AddSymbol {
            portfolio,
            symbol,
            apply,
        } => {
            let plan = session.plan_add_symbol(portfolio, symbol)?;
            out.data("plan", &plan);
            if plan.present {
                say!(out, "{symbol} is there already");
            } else if *apply {
                session.apply_add_symbol(plan)?;
                say!(out, "read back: added");
                out.data("read_back", "added");
            } else {
                say!(
                    out,
                    "would add {symbol} to {}",
                    plan.portfolio.raw["pfName"]
                );
            }
        }
        Job::RemoveSymbol {
            portfolio,
            symbol,
            apply,
        } => {
            let plan = session.plan_remove_symbol(portfolio, symbol)?;
            out.data("plan", &plan);
            if *apply {
                session.apply_remove_symbol(plan)?;
                say!(out, "read back: removed");
                out.data("read_back", "removed");
            } else {
                say!(
                    out,
                    "would remove {symbol} from {}",
                    plan.portfolio.raw["pfName"]
                );
            }
        }
        Job::Move {
            from,
            to,
            symbols,
            apply,
        } => {
            let plan = session.plan_move(from, to, symbols)?;
            out.data("plan", &plan);
            say!(
                out,
                "{} {symbols:?} with {} trades from {} to {}",
                verb(*apply, "move", "would move"),
                plan.trades,
                plan.from.raw["pfName"],
                plan.to.raw["pfName"]
            );
            if *apply {
                session.apply_move(plan)?;
                say!(out, "read back: moved");
                out.data("read_back", "moved");
            }
        }
        Job::Set {
            portfolio,
            name,
            cash_performance,
            in_total,
            apply,
        } => {
            let wanted = PortfolioSettings {
                name: name.clone(),
                cash_performance: *cash_performance,
                in_total: *in_total,
            };
            let plan = session.plan_settings(portfolio, &wanted)?;
            out.data("plan", &plan);
            say!(out, "now {}", state(&plan.portfolio));
            if *apply {
                match session.apply_settings(plan) {
                    Ok(now) => {
                        say!(out, "read back: {}", state(&now));
                        out.data("read_back", now);
                    }
                    Err(Error::NotReadBack {
                        message,
                        found: Some(found),
                    }) => {
                        say!(out, "read back: {}", state(&found));
                        out.data("found", &found);
                        return Err(Error::NotReadBack {
                            message,
                            found: Some(found),
                        });
                    }
                    Err(error) => return Err(error),
                }
            } else {
                say!(out, "would send {}", plan.request);
            }
        }
        Job::Create {
            name,
            currency,
            apply,
        } => {
            let plan = session.plan_create(name, currency)?;
            create(session, plan, *apply, out)?;
        }
        Job::CreateTest { name, apply } => {
            let plan = session.plan_create_test(name)?;
            create(session, plan, *apply, out)?;
        }
        Job::DropTest { portfolio, apply } => {
            let plan = session.plan_drop_test(portfolio)?;
            out.data("plan", &plan);
            say!(
                out,
                "{} {portfolio} {} if empty",
                verb(*apply, "drop", "would drop"),
                plan.name
            );
            if *apply {
                session.apply_drop_test(plan)?;
                say!(out, "read back: gone");
                out.data("read_back", "gone");
            }
        }
    }
    Ok(())
}

fn create(
    session: &mut Session,
    plan: yhfolio::Plan<yhfolio::NewPortfolio>,
    apply: bool,
    out: &mut Out,
) -> Result<()> {
    out.data("plan", &plan);
    say!(
        out,
        "{} {} ({}) · {}",
        verb(apply, "create", "would create"),
        plan.name,
        plan.currency,
        entry::Lang::En.cash_mode(Some(if plan.cash_performance { "AUTO" } else { "OFF" }))
    );
    if apply {
        let made = session.apply_create(plan)?;
        say!(out, "created {}", made.id);
        out.data("read_back", made);
    }
    Ok(())
}

fn allocation_command_line() -> Option<&'static str> {
    let mut words = std::env::args_os().skip(1);
    while let Some(word) = words.next() {
        match word.to_str()? {
            "--profile" => {
                words.next()?;
            }
            "--json" => {}
            s if s.starts_with("--profile=") => {}
            "risk" => return Some("risk"),
            "rebalance" => return Some("rebalance"),
            _ => return None,
        }
    }
    None
}

fn main() {
    let args = match Args::try_parse() {
        Ok(args) => args,
        Err(error) => {
            let json = std::env::args_os()
                .take_while(|a| a != "--")
                .any(|a| a == "--json");
            // Help and the version are not errors and stay text.
            if json && error.use_stderr() {
                output::usage_error(&error.to_string());
                std::process::exit(error.exit_code());
            }
            if error.use_stderr()
                && matches!(entry::Lang::detect(), entry::Lang::Ko)
                && let Some(command) = allocation_command_line()
            {
                eprintln!(
                    "yhfolio: 입력값을 확인하세요. 명령 사용법은 yhfolio {command} --help에서 볼 수 있습니다."
                );
                std::process::exit(error.exit_code());
            }
            error.exit();
        }
    };
    let mut out = Out::new(args.json);
    let (mut session, mut profile) = (None, None);
    let job = args.job.as_ref().unwrap_or(&Job::Home);
    let menu_lang = (matches!(job, Job::Home | Job::Add { file: None, .. })
        && entry::can_prompt(args.json))
    .then(entry::Lang::detect);
    let result = run(&args, &mut out, &mut session, &mut profile, menu_lang);
    if matches!(&result, Err(Error::Cancelled)) {
        let lang = menu_lang.unwrap_or(entry::Lang::En);
        println!(
            "{}",
            lang.text("Nothing was saved.", "저장하지 않았습니다.")
        );
        return;
    }
    let ran = Ran {
        command: job.name(),
        profile: profile.as_deref(),
        apply: job.apply(),
        changes_sent: session.as_ref().map_or(0, Session::changes_sent),
    };
    if result.is_err()
        && let Some(session) = &session
    {
        out.progress(
            session.write_progress(),
            menu_lang.unwrap_or(entry::Lang::En),
            job.name(),
        );
    }
    let korean_menu_error = matches!(menu_lang, Some(entry::Lang::Ko)) && result.is_err();
    let korean_allocation_error = !args.json
        && result.is_err()
        && matches!(job, Job::Risk { .. } | Job::Rebalance { .. })
        && matches!(entry::Lang::detect(), entry::Lang::Ko);
    if korean_menu_error || korean_allocation_error {
        if let Err(ref error) = result {
            let message = if korean_allocation_error {
                output::allocation_error_ko(error)
            } else {
                home::error_ko(error)
            };
            eprintln!("yhfolio: {message}");
        }
    } else {
        out.finish(&ran, result.as_ref().err());
    }
    if let Err(error) = result {
        if !args.json
            && !korean_menu_error
            && !korean_allocation_error
            && let Some(hint) = home::hint(&error)
        {
            eprintln!("{hint}");
        }
        if cfg!(windows)
            && let Some(lang) = menu_lang
        {
            eprintln!(
                "{}",
                lang.text(
                    "Press Enter to close this window.",
                    "창을 닫으려면 Enter를 누르세요."
                )
            );
            let _ = std::io::stdin().read_line(&mut String::new());
        }
        std::process::exit(1);
    }
}
