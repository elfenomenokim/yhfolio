//! The CLI's hand-entry routes, localized prompts, and human-readable add output.
use crate::{csv, output::Out, say};
use chrono::{Datelike, Local, NaiveDate};
use clap::Args;
use rust_decimal::Decimal;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{BufRead, IsTerminal, Write},
    path::Path,
};
use yhfolio::{Addition, Cash, Orders, Portfolio, Result, Session, Trade};

#[derive(Args)]
pub struct Options {
    /// Target portfolio ID (use list to find it)
    #[arg(long)]
    pub portfolio: Option<String>,
    /// YYYYMMDD, YYYY-MM-DD or YYYY/MM/DD (default: exchange session for trades, today for cash)
    #[arg(long)]
    date: Option<String>,
    /// Add one more even if a matching entry exists. Each --apply adds another.
    #[arg(long)]
    pub again: bool,
    /// An optional note stored with the entry
    #[arg(long)]
    note: Option<String>,
    /// Write after planning; without this flag, only preview
    #[arg(long)]
    pub apply: bool,
}

#[derive(Args)]
pub struct TradeArgs {
    symbol: String,
    quantity: String,
    price: String,
    /// Allow this specific old ticker if Yahoo no longer lists it
    #[arg(long, value_name = "SYMBOL")]
    pub allow_delisted: Vec<String>,
    /// Trade commission (zero is allowed)
    #[arg(long)]
    fee: Option<String>,
    #[command(flatten)]
    pub options: Options,
}

#[derive(Args)]
pub struct CashArgs {
    amount: String,
    #[command(flatten)]
    pub options: Options,
}

impl Options {
    fn date(&self) -> Result<String> {
        match self.date.as_deref() {
            Some(text) => csv::date(text)
                .ok_or_else(|| "invalid date; use YYYYMMDD, YYYY-MM-DD or YYYY/MM/DD".into()),
            None => Ok(today()),
        }
    }
}

const KOREAN_NAME_HINT: &str =
    "야후는 한글 이름으로 찾지 못합니다. 6자리 종목 코드나 영어 이름을 입력하세요 (예: 005930).";

fn korean_name(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c, '가'..='힣' | 'ㄱ'..='ㆎ' | '\u{1100}'..='\u{11ff}'))
}

impl TradeArgs {
    pub fn trade(&self, kind: &str) -> Result<Trade> {
        if korean_name(&self.symbol) {
            return Err(KOREAN_NAME_HINT.into());
        }
        if self.symbol.trim().is_empty() || self.symbol.chars().any(char::is_control) {
            return Err("Enter a ticker or a company name.".into());
        }
        Ok(Trade {
            kind: kind.to_owned(),
            symbol: self.symbol.trim().to_ascii_uppercase(),
            date: self.options.date()?,
            quantity: hand_number(&self.quantity, false)
                .ok_or("quantity must be a positive number, e.g. 1,234.5")?,
            price: hand_number(&self.price, false)
                .ok_or("price must be a positive number, e.g. 60,000 or 1,234.56")?,
            commission: self
                .fee
                .as_deref()
                .map(|fee| {
                    hand_number(fee, true)
                        .ok_or("fee must be zero or a positive number, e.g. 1,234.56")
                })
                .transpose()?,
            note: self.options.note.clone().unwrap_or_default(),
        })
    }
}

impl CashArgs {
    pub fn cash(&self, kind: &str) -> Result<Cash> {
        Ok(Cash {
            kind: kind.to_owned(),
            date: self.options.date()?,
            amount: hand_number(&self.amount, false)
                .ok_or("amount must be a positive number, e.g. 1,234.56")?,
            currency: String::new(), // Resolves to the selected portfolio's base currency.
            note: self.options.note.clone().unwrap_or_default(),
        })
    }
}

pub fn template(path: &Path) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    // Excel, including Korean Excel, uses the BOM to identify UTF-8. No example order to submit.
    file.write_all(b"\xef\xbb\xbfdate,type,symbol,quantity,price,fee,note,amount,currency\r\n")?;
    Ok(())
}

pub fn decimal_input(text: &str) -> Option<String> {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    let unsigned = csv::ungroup(digits)?;
    Some(format!("{}{unsigned}", &text[..text.len() - digits.len()]))
}

pub fn hand_number(text: &str, zero_ok: bool) -> Option<f64> {
    csv::number(text, zero_ok)
}

pub fn today() -> String {
    Local::now().format("%Y%m%d").to_string()
}

// A closed market's last trade is a suggestion, not a cutoff for explicit dates.
// Another exchange may already be one calendar day ahead of the computer.
fn trade_dates(quote: Option<&yhfolio::Quote>, pc: &str) -> (String, String) {
    let default = quote.and_then(|q| q.trade_date.as_deref()).unwrap_or(pc);
    let latest = quote
        .and_then(|q| q.exchange_today.as_deref())
        .unwrap_or(pc)
        .max(pc);
    (default.to_owned(), latest.to_owned())
}

#[derive(Clone, Copy)]
pub enum Lang {
    En,
    Ko,
}

fn is_korean(name: &str) -> bool {
    name.split(['-', '_', '.', '@'])
        .next()
        .is_some_and(|lang| lang.eq_ignore_ascii_case("ko"))
}

#[cfg(target_os = "macos")]
fn system_language() -> Option<String> {
    let out = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "AppleLanguages"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout)
        .ok()?
        .lines()
        .map(|line| line.trim_matches(['(', ')', '"', ',', ' ', '\t']))
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

#[cfg(windows)]
fn system_language() -> Option<String> {
    use std::os::windows::process::CommandExt;
    let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot")?)
        .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let out = std::process::Command::new(exe)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "(Get-UICulture).Name",
        ])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn system_language() -> Option<String> {
    None
}

impl Lang {
    pub fn detect() -> Self {
        match std::env::var("YHFOLIO_LANG").as_deref() {
            Ok("ko") => return Self::Ko,
            Ok("en") => return Self::En,
            _ => {}
        }
        let name = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|key| std::env::var(key).ok().filter(|s| !s.is_empty()))
            .or_else(system_language);
        if name.as_deref().is_some_and(is_korean) {
            Self::Ko
        } else {
            Self::En
        }
    }

    pub fn text<'a>(self, en: &'a str, ko: &'a str) -> &'a str {
        match self {
            Self::En => en,
            Self::Ko => ko,
        }
    }

    pub fn day(self, value: &str) -> String {
        let Ok(date) = NaiveDate::parse_from_str(value, "%Y%m%d") else {
            return value.to_owned();
        };
        let week = date.weekday().num_days_from_monday() as usize;
        let name = match self {
            Self::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"][week],
            Self::Ko => ["월", "화", "수", "목", "금", "토", "일"][week],
        };
        format!("{} ({name})", date.format("%Y-%m-%d"))
    }

    pub fn kind(self, kind: &str) -> &str {
        match self {
            Self::En => kind,
            Self::Ko => match kind {
                "BUY" => "매수",
                "SELL" => "매도",
                "DEPOSIT" => "입금",
                "WITHDRAWAL" => "출금",
                "FEE" => "수수료",
                "INCOME" => "수입",
                _ => kind,
            },
        }
    }

    pub fn saving(self) {
        println!(
            "{}",
            self.text(
                "Saving in Yahoo. Keep this window open.",
                "야후에 저장하는 중입니다. 창을 닫지 마세요."
            )
        );
        let _ = std::io::stdout().flush();
    }

    pub fn finished(self, count: usize) -> String {
        match (self, count) {
            (_, 0) => self
                .text("No changes made.", "저장하지 않았습니다.")
                .to_owned(),
            (Self::En, 1) => "Confirmed in Yahoo: 1 entry saved.".to_owned(),
            (Self::En, _) => format!("Confirmed in Yahoo: {count} entries saved."),
            (Self::Ko, _) => format!("야후에 {count}건을 저장했습니다."),
        }
    }

    pub fn quote_warning(self, symbol: &str, unit: Option<&str>, currency: &str) -> Option<String> {
        match (unit, self) {
            (Some(unit), _) if unit == currency => None,
            (Some("GBp"), Self::En) => Some(format!(
                "{symbol} is quoted in GBp; this portfolio uses {currency}. Use pence, not pounds. Yahoo converts prices for automatic cash balances."
            )),
            (Some("GBp"), Self::Ko) => Some(format!(
                "{symbol} 단가는 GBp(펜스)입니다. 펜스로 입력하면 야후가 자동 잔액 계산 시 환산합니다."
            )),
            (Some(unit), Self::En) => Some(format!(
                "{symbol}: Enter the price in {unit}. Yahoo converts it for the {currency} cash balance."
            )),
            (Some(unit), Self::Ko) => Some(format!(
                "{symbol} 단가는 {unit} 단위로 입력하세요. 현금 잔액은 야후가 {currency} 단위로 환산합니다."
            )),
            (None, Self::En) => Some(format!(
                "Listing currency unavailable for {symbol}. Check the price unit."
            )),
            (None, Self::Ko) => Some(format!(
                "{symbol} 시세 통화를 확인할 수 없습니다. 가격 단위를 확인하세요."
            )),
        }
    }

    pub fn cash_mode(self, mode: Option<&str>) -> &'static str {
        match mode {
            Some("AUTO") => self.text("Trades change cash.", "매매에 따라 현금 잔액이 바뀝니다."),
            Some("OFF") => self.text(
                "Trades do not change cash.",
                "매매해도 현금 잔액은 그대로입니다.",
            ),
            _ => self.text("Cash setting unknown.", "현금 설정을 확인할 수 없습니다."),
        }
    }

    pub fn show_saved_cash(self, p: &Portfolio) {
        let value = p
            .cash
            .map(|n| cash_balance(n, p.cash_currency().unwrap_or("?")))
            .unwrap_or_else(|| self.text("not shown", "표시되지 않음").to_owned());
        println!(
            "{}: {value}",
            self.text("Yahoo cash after saving", "저장 후 야후 현금 잔액")
        );
    }

    pub fn cash_after_save(self, session: &mut Session, id: &str) -> Result<Portfolio> {
        match session.portfolio(id) {
            Ok(p) => {
                self.show_saved_cash(&p);
                Ok(p)
            }
            Err(error) => {
                eprintln!("{}", self.text(
                    "Entry confirmed. Could not refresh cash. Check Yahoo, don't enter it again.",
                    "내역은 저장됐지만 잔액을 읽지 못했습니다. 다시 입력하지 말고 야후에서 확인하세요."
                ));
                Err(error)
            }
        }
    }

    pub fn dividend_reminder(self, sale: bool) -> &'static str {
        if sale {
            self.text(
                "Yahoo may recalculate past dividends after a sale; use your broker's cash balance.",
                "매도 후 야후가 과거 배당을 다시 계산할 수 있으니 현금 잔액은 증권사를 기준으로 보세요.",
            )
        } else {
            self.text(
                "Yahoo may recalculate past dividends; use your broker's cash balance.",
                "야후가 과거 배당을 다시 계산할 수 있으니 현금 잔액은 증권사를 기준으로 보세요.",
            )
        }
    }

    pub fn preview(
        self,
        out: &Out,
        plan: &Addition,
        applying: bool,
        guided: bool,
        quotes: &BTreeMap<String, yhfolio::Quote>,
    ) {
        let pf = &plan.portfolio;
        let currency = pf
            .currency
            .as_deref()
            .unwrap_or(self.text("currency unknown", "통화 미확인"));
        let cash_currency = pf.cash_currency().unwrap_or(currency);
        let heading = self.text("Portfolio", "포트폴리오");
        if guided {
            say!(out, "{heading}: {:?} ({currency})", pf.name);
        } else {
            say!(out, "{heading}: {} ({})", pf.id, pf.raw["pfName"]);
        }
        if pf.is_watchlist() {
            say!(
                out,
                "{}",
                self.text(
                    "This is a watch list, not a trade portfolio.",
                    "거래용 포트폴리오가 아닌 관심 목록입니다."
                )
            );
        }
        let (trades, cash) = (plan.already_there_trades, plan.already_there_cash);
        if trades != 0 || cash != 0 {
            say!(
                out,
                "{}",
                match self {
                    Self::En => format!(
                        "Duplicates skipped in this input: {trades} trades, {cash} cash entries."
                    ),
                    Self::Ko => format!("중복으로 건너뛴 내역: 거래 {trades}건, 현금 {cash}건."),
                }
            );
        }
        if !plan.trades.is_empty() || !plan.cash.is_empty() {
            let heading = if applying {
                self.text("Entering:", "저장할 내역:")
            } else {
                self.text("Preview:", "미리보기:")
            };
            say!(out, "{heading}");
        }
        for planned in &plan.trades {
            let t = &planned.trade;
            let day = self.day(&t.date);
            let kind = self.kind(&t.kind);
            let unit = quotes
                .get(&t.symbol)
                .and_then(|q| q.currency.as_deref())
                .unwrap_or(self.text("(unit unverified)", "(단위 미확인)"));
            let label = quotes
                .get(&t.symbol)
                .and_then(|q| q.name.as_deref())
                .map_or_else(
                    || t.symbol.clone(),
                    |name| format!("{} ({})", t.symbol, name.escape_debug()),
                );
            let fee = t.commission.map_or_else(String::new, |fee| {
                let mark = if planned.commission_estimated {
                    self.text(" (estimated)", " (예상)")
                } else {
                    ""
                };
                format!(
                    ", {} {}{mark}",
                    self.text("fee", "수수료"),
                    money(fee, currency)
                )
            });
            let note = shown_note(t.note.as_str()).map_or_else(String::new, |text| {
                format!(", {} {text:?}", self.text("note", "메모"))
            });
            let price = money(t.price, unit);
            let row = match self {
                Self::En => format!("{kind} {} {label} at {price}", t.quantity),
                Self::Ko => format!("{label} {}주를 {price}에 {kind}", t.quantity),
            };
            say!(out, "{day}  {row}{fee}{note}");
        }
        for c in &plan.cash {
            let note = shown_note(&c.note).map_or_else(String::new, |text| {
                format!(", {} {text:?}", self.text("note", "메모"))
            });
            say!(
                out,
                "{}  {} {}{note}",
                self.day(&c.date),
                self.kind(&c.kind),
                money(c.amount, &c.currency)
            );
        }
        if !pf.is_watchlist() {
            let cash = plan
                .cash_now
                .map(|n| cash_balance(n, cash_currency))
                .unwrap_or_else(|| self.text("not shown", "표시되지 않음").to_owned());
            say!(
                out,
                "{}: {cash}. {}",
                self.text("Current Yahoo cash", "현재 야후 현금 잔액"),
                self.cash_mode(pf.cash_performance.as_deref())
            );
        }
    }
}

pub fn korean_warnings(plan: &Addition) {
    use yhfolio::AdditionWarning;
    let unit = plan.portfolio.currency.as_deref().unwrap_or("?");
    let fee = |value: &Option<rust_decimal::Decimal>| {
        value.map_or_else(
            || "미기재".to_owned(),
            |v| format!("{} {unit}", v.normalize()),
        )
    };
    for warning in &plan.typed_warnings {
        match warning {
            AdditionWarning::Oversold {
                symbol,
                date,
                held,
                sold,
            } => {
                eprintln!(
                    "주의: {} {symbol} 매도 수량({sold})이 당시 보유 수량({held})보다 많습니다. 공매도나 누락된 거래가 있는지 확인하세요. 매도 대금이 야후 잔액에 반영되지 않을 수 있습니다.",
                    Lang::Ko.day(date)
                );
            }
            AdditionWarning::AlreadyThereDiffers {
                symbol,
                date,
                fee_yahoo,
                fee_input,
                note_yahoo,
                note_input,
            } => {
                eprintln!(
                    "{} {symbol}: 이미 있어 건너뛰었습니다. 수수료와 메모를 확인하세요.",
                    Lang::Ko.day(date)
                );
                eprintln!(
                    "  야후: {} / {note_yahoo:?}\n  입력: {} / {note_input:?}",
                    fee(fee_yahoo),
                    fee(fee_input)
                );
            }
        }
    }
    for warning in &plan.warnings {
        if !plan
            .typed_warnings
            .iter()
            .any(|w| w.to_string() == *warning)
        {
            cash_warnings(std::slice::from_ref(warning));
        }
    }
}

pub fn cash_warnings(warnings: &[String]) {
    for warning in warnings {
        if warning.starts_with("Skipped the daily cash check") {
            eprintln!(
                "통화가 다르거나 확인되지 않아 날짜별 잔액을 계산하지 않았습니다. 야후에서 자동으로 잔액을 계산할 때는 통화를 환산합니다."
            );
        } else if warning.starts_with("dated cash falls below zero") {
            eprintln!("주의: 현금 잔액이 마이너스가 되는 날이 있습니다. 증권사 잔액도 확인하세요.");
        } else {
            eprintln!("주의: 배당 내역 일부를 확인하지 못했습니다. 현금 잔액을 따로 확인하세요.");
        }
    }
}

pub fn shown_note(note: &str) -> Option<&str> {
    (!matches!(note.trim(), "" | "-")).then_some(note)
}

fn grouped(text: &str) -> String {
    let mut result = text.to_owned();
    let start = usize::from(text.starts_with(['-', '+']));
    let mut end = text.find('.').unwrap_or(text.len());
    while end > start + 3 {
        end -= 3;
        result.insert(end, ',');
    }
    result
}

pub fn balance_amount(value: Decimal, currency: &str) -> String {
    let text = match currency {
        "KRW" | "JPY" | "CLP" | "VND" => value.round().to_string(),
        "USD" => format!("{:.2}", value.round_dp(2)),
        _ => value.normalize().to_string(),
    };
    grouped(&text)
}

fn cash_balance(value: f64, currency: &str) -> String {
    let amount = Decimal::from_str_exact(&value.to_string())
        .map(|n| balance_amount(n, currency))
        .unwrap_or_else(|_| value.to_string());
    format!("{amount} {currency}")
}

// A price or fee in a preview must never hide fractional precision the user entered.
pub fn money(value: f64, currency: &str) -> String {
    let mut text = value.to_string();
    if currency == "USD"
        && text
            .split_once('.')
            .is_none_or(|(_, fraction)| fraction.len() < 2)
    {
        text = format!("{value:.2}");
    }
    format!("{} {currency}", grouped(&text))
}

pub fn can_prompt(json: bool) -> bool {
    !json && std::io::stdin().is_terminal() && std::io::stdout().is_terminal()
}

pub struct Dialogue<R, W> {
    input: R,
    output: W,
    lang: Lang,
}

impl<R: BufRead, W: Write> Dialogue<R, W> {
    pub fn new(input: R, output: W, lang: Lang) -> Self {
        Self {
            input,
            output,
            lang,
        }
    }

    pub fn language(&self) -> Lang {
        self.lang
    }

    pub fn ask<T>(
        &mut self,
        label: &str,
        default: Option<(&str, &str)>,
        parse: impl Fn(&str) -> Option<T>,
        reason: &str,
    ) -> Result<T> {
        let mut reply = String::new();
        loop {
            write!(self.output, "{label}")?;
            if let Some((shown, _)) = default {
                write!(self.output, " [{shown}]")?;
            }
            write!(self.output, ": ")?;
            self.output.flush()?;
            reply.clear();
            if self.input.read_line(&mut reply)? == 0 {
                return Err(self
                    .lang
                    .text(
                        "input ended; nothing was written",
                        "입력이 끝나 이 작업은 반영하지 않았습니다.",
                    )
                    .into());
            }
            let mut text = reply.trim();
            if text == "/cancel" {
                return Err(yhfolio::Error::Cancelled);
            }
            if text.is_empty()
                && let Some((_, fallback)) = default
            {
                text = fallback;
            }
            if let Some(value) = parse(text) {
                return Ok(value);
            }
            writeln!(self.output, "{reason}")?;
        }
    }

    pub fn yes_no(&mut self, label: &str) -> Result<bool> {
        self.ask(
            label,
            Some((
                self.lang
                    .text("y/N, Enter = no", "예/아니요, Enter = 아니요"),
                "no",
            )),
            |text| match text.to_ascii_lowercase().as_str() {
                "y" | "yes" | "예" | "네" => Some(true),
                "n" | "no" | "아니요" | "아니오" => Some(false),
                _ => None,
            },
            self.lang
                .text("Answer yes or no.", "예 또는 아니요로 답해 주세요."),
        )
    }

    pub fn enter(&mut self) -> Result<bool> {
        self.yes_no(self.lang.text("Save these in Yahoo?", "야후에 저장할까요?"))
    }

    pub fn portfolio(&mut self, choices: &[Portfolio]) -> Result<String> {
        Ok(self.pick(choices)?.id.clone())
    }

    pub fn pick<'a>(&mut self, choices: &'a [Portfolio]) -> Result<&'a Portfolio> {
        let lang = self.lang;
        for (i, p) in choices.iter().enumerate() {
            let kind = match p.kind.as_deref() {
                Some("WATCHLIST") => lang.text(" · watch list", " · 관심 목록"),
                Some("MANUAL_PORTFOLIO") => "",
                _ => lang.text(" · type unknown", " · 유형 미확인"),
            };
            let currency = p.currency.as_deref().unwrap_or("?");
            write!(self.output, "  {}. {:?} ({currency}){kind}", i + 1, p.name)?;
            if choices
                .iter()
                .any(|q| q.id != p.id && q.name.eq_ignore_ascii_case(&p.name))
            {
                write!(self.output, " · {}", p.id.escape_debug())?;
            }
            writeln!(self.output)?;
        }
        self.ask(
            lang.text("Portfolio number or name", "포트폴리오 번호 또는 이름"),
            (choices.len() == 1).then_some(("1", "1")),
            |text| find_portfolio(choices, text),
            lang.text(
                "Use a unique name or list number. If a name is also a number, type #2 for row 2.",
                "목록의 번호나 이름을 입력하세요. 이름과 번호가 겹치면 2번은 #2로 선택하세요.",
            ),
        )
    }

    fn date(&mut self, default: &str, latest: &str, label: &str) -> Result<String> {
        let lang = self.lang;
        let shown = lang.day(default);
        loop {
            let date = self.ask(
                label,
                Some((&shown, default)),
                csv::date,
                lang.text(
                    "Use a real year-first date: YYYYMMDD, YYYY-MM-DD or YYYY/MM/DD.",
                    "날짜는 연도부터 입력해 주세요. 예: 2026-12-15",
                ),
            )?;
            if date.as_str() <= latest {
                return Ok(date);
            }
            writeln!(
                self.output,
                "{}",
                lang.text(
                    "The date cannot be after today.",
                    "오늘 이후 날짜는 입력할 수 없습니다."
                )
            )?;
        }
    }

    pub fn trades(
        &mut self,
        now: &str,
        currency: &str,
        mut check_symbol: impl FnMut(&str) -> Result<Checked>,
    ) -> Result<Vec<Trade>> {
        let lang = self.lang;
        let mut trades = Vec::new();
        loop {
            let kind = self.ask(
                lang.text("Buy or sell", "매수 / 매도"),
                Some((lang.text("buy", "매수"), "buy")),
                |text| match text.to_ascii_lowercase().as_str() {
                    "buy" | "b" | "매수" => Some("BUY"),
                    "sell" | "s" | "매도" => Some("SELL"),
                    _ => None,
                },
                lang.text("Enter buy or sell.", "매수 또는 매도를 입력해 주세요."),
            )?;
            let mut missing = None;
            let mut suggestions: Vec<(String, String)> = Vec::new();
            let mut unit = lang.text("unit unverified", "단위 미확인").to_owned();
            let mut default = now.to_owned();
            let mut latest = now.to_owned();
            let symbol = loop {
                let symbol = self.ask(
                    lang.text(
                        "Yahoo symbol (e.g. AAPL, 005930.KS)",
                        "야후 종목 코드 (예: AAPL, 005930.KS)",
                    ),
                    None,
                    |text| {
                        if text == "/keep" && missing.is_some() {
                            return Some(text.to_owned());
                        }
                        if text.len() == 1
                            && !suggestions.is_empty()
                            && let Ok(n) = text.parse::<usize>()
                        {
                            return suggestions.get(n.checked_sub(1)?).map(|(s, _)| s.clone());
                        }
                        (!text.is_empty()
                            && !text.starts_with('/')
                            && !text.chars().any(char::is_control))
                        .then(|| text.to_ascii_uppercase())
                    },
                    lang.text(
                        "Enter a Yahoo ticker such as AAPL.",
                        "야후 종목 코드를 입력해 주세요. 예: 005930.KS",
                    ),
                )?;
                if let Some(previous) = missing.take().filter(|_| symbol == "/keep") {
                    break previous;
                }
                suggestions.clear();
                if korean_name(&symbol) {
                    writeln!(self.output, "{KOREAN_NAME_HINT}")?;
                    continue;
                }
                let checked = check_symbol(&symbol)?;
                if let Checked::Quoted(quote) = checked {
                    (default, latest) = trade_dates(Some(&quote), now);
                    if let Some(listing) = quote.currency {
                        if listing != currency {
                            match lang {
                                Lang::En => writeln!(
                                    self.output,
                                    "{symbol}: use {listing}, not {currency}."
                                )?,
                                Lang::Ko => writeln!(
                                    self.output,
                                    "{symbol}: {currency}가 아닌 {listing} 단위로 입력하세요."
                                )?,
                            }
                        }
                        unit = listing;
                    }
                    break symbol;
                }
                let Checked::NotFound(hits) = checked else {
                    break symbol;
                };
                let valid = csv::valid_symbol(&symbol);
                if !hits.is_empty() {
                    match lang {
                        Lang::En => writeln!(self.output, "Choose a ticker for {symbol}.")?,
                        Lang::Ko => writeln!(self.output, "{symbol}에 맞는 종목을 고르세요.")?,
                    }
                    for (i, (ticker, name)) in hits.iter().enumerate() {
                        writeln!(
                            self.output,
                            "  {}. {}  {}",
                            i + 1,
                            ticker.escape_debug(),
                            name.escape_debug()
                        )?;
                    }
                    writeln!(
                        self.output,
                        "{}",
                        lang.text(
                            "Enter a number or another ticker.",
                            "번호나 다른 종목 코드를 입력하세요."
                        )
                    )?;
                } else if valid {
                    match lang {
                        Lang::En => writeln!(
                            self.output,
                            "Yahoo did not find {symbol}. Correct the code or type /keep for a delisted holding."
                        )?,
                        Lang::Ko => writeln!(
                            self.output,
                            "야후에서 {symbol}을 찾지 못했습니다. 코드를 고치거나 상장폐지된 종목이면 /keep을 입력하세요."
                        )?,
                    }
                } else {
                    writeln!(
                        self.output,
                        "{}",
                        lang.text(
                            "No match. Try a ticker.",
                            "일치하는 종목이 없습니다. 종목 코드를 입력하세요."
                        )
                    )?;
                }
                missing = valid.then_some(symbol);
                suggestions = hits;
            };
            let reason = lang.text(
                "Enter a number greater than zero. For example: 60,000 or 1,234.56.",
                "0보다 큰 숫자를 입력해 주세요. 예: 60,000 또는 1,234.56",
            );
            let quantity = self.ask(
                lang.text("Quantity (e.g. 0.5)", "수량 (예: 0.5)"),
                None,
                |text| hand_number(text, false),
                reason,
            )?;
            let price = self.ask(
                &format!("{} ({unit})", lang.text("Unit price", "단가")),
                None,
                |text| hand_number(text, false),
                reason,
            )?;
            let date = self.date(
                &default,
                &latest,
                lang.text(
                    "Trade date at the exchange (e.g. 2026-12-15)",
                    "거래일, 거래소 현지 날짜 (예: 2026-12-15)",
                ),
            )?;
            trades.push(Trade {
                kind: kind.to_owned(),
                symbol,
                quantity,
                price,
                date,
                commission: None,
                note: String::new(),
            });
            if !self.yes_no(lang.text("Add another trade?", "거래를 한 건 더 입력할까요?"))?
            {
                return Ok(trades);
            }
        }
    }
}

pub fn portfolios(session: &mut Session) -> Result<Vec<Portfolio>> {
    let mut rows = session.portfolios()?;
    sort_portfolios(&mut rows);
    Ok(rows)
}

pub fn sort_portfolios(rows: &mut [Portfolio]) {
    rows.sort_by_key(|p| {
        let traded = p.raw["trades"].as_array().is_some_and(|t| !t.is_empty())
            || p.raw["positions"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|row| matches!(row["holdingsState"].as_str(), Some("OPEN" | "CLOSED")));
        match p.kind.as_deref() {
            Some("MANUAL_PORTFOLIO") if traded => 0,
            Some("MANUAL_PORTFOLIO") => 1,
            Some("WATCHLIST") => 3,
            _ => 2,
        }
    });
}

fn find_portfolio<'a>(choices: &'a [Portfolio], text: &str) -> Option<&'a Portfolio> {
    let by_number = |digits: &str| {
        digits
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|n| choices.get(n))
    };
    if let Some(number) = text.strip_prefix('#') {
        return by_number(number);
    }
    if text.bytes().all(|b| b.is_ascii_digit())
        && let Some(p) = by_number(text)
    {
        return (!choices.iter().any(|q| q.name == text && q.id != p.id)).then_some(p);
    }
    if let Some(p) = choices.iter().find(|p| p.id == text) {
        return Some(p);
    }
    let mut matching = choices
        .iter()
        .filter(|p| p.name == text || p.name.eq_ignore_ascii_case(text));
    let first = matching.next()?;
    matching.next().is_none().then_some(first)
}

pub fn choose_portfolio(
    session: &mut Session,
    id: Option<&str>,
    interactive: bool,
    choose: impl FnOnce(&[Portfolio]) -> Result<String>,
) -> Result<String> {
    // Keep existing ID-based scripts on their original read path.
    if let Some(id) = id.filter(|id| id.starts_with("p_") || id.starts_with("mfap_")) {
        return Ok(id.to_owned());
    }
    let all = portfolios(session)?;
    select_portfolio(&all, id, interactive, choose)
}

fn select_portfolio(
    all: &[Portfolio],
    id: Option<&str>,
    interactive: bool,
    choose: impl FnOnce(&[Portfolio]) -> Result<String>,
) -> Result<String> {
    if let Some(number) = id
        && number.bytes().all(|b| b.is_ascii_digit())
        && all.iter().any(|p| p.name == number)
        && find_portfolio(all, number).is_none()
    {
        return Err(format!("Portfolio {number} is ambiguous: a name also looks like a list number. Use yhfolio list and pass the exact portfolio ID.").into());
    }
    if let Some(found) = id.and_then(|text| find_portfolio(all, text)) {
        return Ok(found.id.clone());
    }
    match all {
        [] => Err("No portfolios found. Run yhfolio and choose Create portfolio.".into()),
        [only] if !interactive && id.is_none() => Ok(only.id.clone()),
        _ if interactive => choose(all),
        _ => {
            let lines = all
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    format!(
                        "  {}. {:?} ({}){}",
                        i + 1,
                        p.name,
                        p.id.escape_debug(),
                        if p.is_watchlist() {
                            " · watch list"
                        } else {
                            ""
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join("\n");
            Err(format!("Choose a portfolio number, name or ID:\n{lines}").into())
        }
    }
}

pub fn target(session: &mut Session, id: Option<&str>, json: bool) -> Result<String> {
    choose_portfolio(session, id, can_prompt(json), |choices| {
        if id.is_none()
            && let [only] = choices
        {
            return Ok(only.id.clone());
        }
        Dialogue::new(std::io::stdin().lock(), std::io::stdout(), Lang::En).portfolio(choices)
    })
}

pub(crate) fn target_from(choices: &[Portfolio], selector: &str, json: bool) -> Result<String> {
    if selector.starts_with("p_") || selector.starts_with("mfap_") {
        return Ok(selector.to_owned());
    }
    select_portfolio(choices, Some(selector), can_prompt(json), |choices| {
        Dialogue::new(std::io::stdin().lock(), std::io::stdout(), Lang::En).portfolio(choices)
    })
}

#[derive(Clone)]
pub enum Checked {
    Quoted(yhfolio::Quote),
    NotFound(Vec<(String, String)>),
    Unavailable,
}

pub fn checked_quote(session: &Session, symbol: &str) -> Result<Checked> {
    let checked = |why: &str| format!("Could not check {symbol} on Yahoo Finance: {why}");
    if korean_name(symbol) {
        return Err(KOREAN_NAME_HINT.into());
    }
    // A multi-word company name cannot be a ticker. Never submit it as a delisted symbol.
    let quote = if csv::valid_symbol(symbol) {
        session.quote(symbol)
    } else {
        Ok(None)
    };
    match quote {
        Ok(Some(quote)) => Ok(Checked::Quoted(quote)),
        Ok(None) => match session.search_symbols(symbol) {
            Ok(hits) => Ok(Checked::NotFound(hits)),
            Err(e) if e.ends_the_session() => Err(e),
            Err(_) => Ok(Checked::NotFound(Vec::new())),
        },
        Err(yhfolio::Error::Refused(why)) => Err(yhfolio::Error::Refused(checked(&why))),
        Err(yhfolio::Error::Resting(why)) => Err(yhfolio::Error::Resting(checked(&why))),
        Err(yhfolio::Error::SignedOut(why)) => Err(yhfolio::Error::SignedOut(checked(&why))),
        Err(yhfolio::Error::Other(_)) => Ok(Checked::Unavailable),
        Err(error) => Err(error),
    }
}

pub fn fill_cash_currency(session: &mut Session, orders: &mut Orders) -> Result<()> {
    if orders.cash.iter().any(|row| row.currency.is_empty()) {
        let pf = session.portfolio(&orders.portfolio)?;
        let currency = pf.cash_currency().filter(|c| csv::valid_currency(c))
            .ok_or("Yahoo did not supply a cash currency. Include a currency on each cash row in a file.")?.to_owned();
        for row in orders.cash.iter_mut().filter(|row| row.currency.is_empty()) {
            row.currency.clone_from(&currency);
        }
    }
    Ok(())
}

pub fn guided(session: &mut Session, id: Option<&str>, lang: Lang, out: &mut Out) -> Result<()> {
    let mut prompts = Dialogue::new(std::io::stdin().lock(), std::io::stdout(), lang);
    println!(
        "{}",
        lang.text(
            "Type /cancel to go back without saving.",
            "저장하지 않고 돌아가려면 /cancel을 입력하세요."
        )
    );
    let choices = portfolios(session)?;
    if choices.is_empty() {
        return Err("No portfolios found. Run yhfolio and choose Create portfolio.".into());
    }
    let target = match id.and_then(|id| find_portfolio(&choices, id)) {
        Some(p) => p,
        None => prompts.pick(&choices)?,
    };
    guided_in(session, target, &mut prompts, out, false)
}

pub fn guided_in(
    session: &mut Session,
    target: &Portfolio,
    prompts: &mut Dialogue<impl BufRead, impl Write>,
    out: &mut Out,
    cash_only: bool,
) -> Result<()> {
    let lang = prompts.language();
    let mut checked = BTreeMap::new();
    let mut orders = Orders {
        portfolio: target.id.clone(),
        trades: vec![],
        cash: vec![],
        expect: Default::default(),
    };
    if cash_only {
        let Some(currency) = target
            .cash_currency()
            .filter(|code| csv::valid_currency(code))
        else {
            println!(
                "{}",
                lang.text(
                    "No cash currency from Yahoo. Check the portfolio in Yahoo Finance.",
                    "야후에 현금 통화가 없습니다. 야후 파이낸스에서 포트폴리오를 확인하세요."
                )
            );
            return Ok(());
        };
        let kind = prompts.ask(
            lang.text("1. Deposit   2. Withdrawal", "1. 입금   2. 출금"),
            None,
            |s| match s.to_ascii_lowercase().as_str() {
                "1" | "deposit" | "입금" => Some("DEPOSIT"),
                "2" | "withdraw" | "withdrawal" | "출금" => Some("WITHDRAWAL"),
                _ => None,
            },
            lang.text("Enter 1 or 2.", "1 또는 2를 입력하세요."),
        )?;
        let amount = prompts.ask(
            &format!("{} ({currency})", lang.text("Amount", "금액")),
            None,
            |s| hand_number(s, false),
            lang.text(
                "Enter a positive amount, e.g. 1,234.56.",
                "0보다 큰 금액을 입력하세요. 예: 1,234.56",
            ),
        )?;
        let now = today();
        let date = prompts.date(
            &now,
            &now,
            lang.text("Date (e.g. 2026-12-15)", "입출금일 (예: 2026-12-15)"),
        )?;
        orders.cash.push(Cash {
            kind: kind.to_owned(),
            amount,
            date,
            currency: currency.to_owned(),
            note: String::new(),
        });
    } else {
        let currency = target
            .currency
            .as_deref()
            .unwrap_or(lang.text("currency unknown", "통화 미확인"));
        orders.trades = prompts.trades(&today(), currency, |symbol| {
            if !checked.contains_key(symbol) {
                checked.insert(symbol.to_owned(), checked_quote(session, symbol)?);
            }
            Ok(checked[symbol].clone())
        })?;
    }
    crate::add(
        session,
        &orders,
        crate::AddMode::Confirm(
            &mut |existing| {
                let Some(row) = existing else {
                    return prompts.enter();
                };
                let currency = target.currency.as_deref().unwrap_or("?");
                let unit = row
                    .symbol
                    .as_ref()
                    .and_then(|s| checked.get(s))
                    .and_then(|value| match value {
                        Checked::Quoted(quote) => quote.currency.as_deref(),
                        _ => None,
                    })
                    .unwrap_or("?");
                println!(
                    "{}: {}",
                    lang.text("Already in Yahoo", "야후에 있는 내역"),
                    crate::home::describe(row, currency, unit, lang)
                );
                prompts.yes_no(lang.text(
                    "This entry already exists. Record one more?",
                    "같은 내역이 이미 있습니다. 하나 더 기록할까요?",
                ))
            },
            &checked,
        ),
        None,
        out,
        lang,
    )
}

pub fn single(
    session: &mut Session,
    options: &Options,
    allow_delisted: &[String],
    trades: Vec<Trade>,
    cash: Vec<Cash>,
    out: &mut Out,
    lang: Lang,
) -> Result<()> {
    let interactive = can_prompt(out.json);
    let portfolio = choose_portfolio(
        session,
        options.portfolio.as_deref(),
        interactive,
        |choices| {
            // A single portfolio is unambiguous for the one-line route.
            if options.portfolio.is_none()
                && let [only] = choices
            {
                return Ok(only.id.clone());
            }
            Dialogue::new(std::io::stdin().lock(), std::io::stdout(), lang).portfolio(choices)
        },
    )?;
    let mut orders = Orders {
        portfolio,
        trades,
        cash,
        expect: Default::default(),
    };
    fill_cash_currency(session, &mut orders)?;
    let quote = if let [trade] = orders.trades.as_mut_slice() {
        let checked = checked_quote(session, &trade.symbol)?;
        let (default, latest) = trade_dates(
            match &checked {
                Checked::Quoted(quote) => Some(quote),
                _ => None,
            },
            &today(),
        );
        if options.date.is_none() {
            trade.date = default;
        }
        if trade.date > latest {
            return Err("The trade date cannot be after today.".into());
        }
        Some(checked)
    } else {
        None
    };
    crate::add(
        session,
        &orders,
        crate::AddMode::Single {
            options,
            allow_delisted,
            quote,
        },
        None,
        out,
        lang,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seoul_session_can_be_a_day_ahead_of_the_computer() {
        let quote = yhfolio::Quote {
            trade_date: Some("20261229".into()),
            exchange_today: Some("20261229".into()),
            ..Default::default()
        };
        let (default, latest) = trade_dates(Some(&quote), "20261228");
        assert_eq!(default, "20261229");
        assert_eq!(latest, default);
        let mut prompt = Dialogue::new(&b"\n"[..], Vec::new(), Lang::En);
        assert_eq!(
            prompt.date(&default, &latest, "Trade date").unwrap(),
            default
        );
    }

    #[test]
    fn hand_entry_and_balances_use_explicit_separators() {
        assert_eq!(hand_number("60,000", false), Some(60000.0));
        assert_eq!(hand_number("1,234,567.5", false), Some(1234567.5));
        assert_eq!(hand_number("60,5", false), None);
        assert_eq!(hand_number("1.234,56", false), None);
        assert_eq!(cash_balance(418650.314, "KRW"), "418,650 KRW");
        assert_eq!(cash_balance(3200.115, "USD"), "3,200.12 USD");
        assert_eq!(money(0.001, "USD"), "0.001 USD");
    }

    #[test]
    fn wrong_answers_retry_and_defaults_are_visible() {
        let input = b"mystery\n\n\nfern\n0\n2\nxx\n9.25\n03/04/2026\n\nmaybe\nno\n\n";
        let mut transcript = Vec::new();
        let mut ask = Dialogue::new(&input[..], &mut transcript, Lang::En);
        let trades = ask
            .trades("20261215", "USD", |_| {
                Ok(Checked::Quoted(yhfolio::Quote {
                    name: None,
                    currency: Some("USD".into()),
                    ..Default::default()
                }))
            })
            .unwrap();
        assert_eq!(trades.len(), 1);
        assert_eq!(
            (&*trades[0].kind, &*trades[0].symbol, &*trades[0].date),
            ("BUY", "FERN", "20261215")
        );
        assert!(!ask.enter().unwrap());
        let text = String::from_utf8(transcript).unwrap();
        for message in [
            "Buy or sell [buy]:",
            "Enter buy or sell.",
            "Enter a Yahoo ticker such as AAPL.",
            "Enter a number greater than zero.",
            "Trade date at the exchange (e.g. 2026-12-15) [2026-12-15 (Tue)]:",
            "Use a real year-first date:",
            "Answer yes or no.",
            "Save these in Yahoo? [y/N, Enter = no]:",
        ] {
            assert!(text.contains(message), "missing: {message}; {text}");
        }
    }

    #[test]
    fn korean_answers_and_end_of_input_cannot_agree_by_accident() {
        let input = "매도\nMOSS\n1\n10\n\n아니요\n예\n";
        let mut transcript = Vec::new();
        let mut ask = Dialogue::new(input.as_bytes(), &mut transcript, Lang::Ko);
        assert_eq!(
            ask.trades("20261215", "USD", |_| Ok(Checked::Quoted(yhfolio::Quote {
                name: None,
                currency: Some("USD".into()),
                ..Default::default()
            })))
            .unwrap()[0]
                .kind,
            "SELL"
        );
        assert!(ask.enter().unwrap());
        assert!(ask.enter().is_err());
        let text = String::from_utf8(transcript).unwrap();
        assert!(text.contains("거래일, 거래소 현지 날짜 (예: 2026-12-15) [2026-12-15 (화)]"));
        assert!(text.contains("야후에 저장할까요?"));
        assert!(is_korean("ko-KR"));
        assert!(!is_korean("en_KR"));
    }
}
