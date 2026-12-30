//! An estimate of Korean capital-gains tax on foreign-listed shares sold in one year.
//!
//! Rules, checked on 2026-12-30: Income Tax Act §94①3다 (foreign shares), §98 (the day the money
//! settles), §102② and §103①2 (gains and losses netted, ₩2,500,000 deducted once a year),
//! §104①12 (20%, local tax a tenth of it), §118② with §118-4 and Decree §178-5① (won at the base
//! rate of the day money is received or paid), Decree §162⑤ (first in, first out); National Tax
//! Service reply 서면-2022-국제세원-0764 also accepts a broker's moving average.
//! Nothing here reads the network.

use crate::returns::{
    Market, Series, Trade, currency_of, gather, gather_charts, kept_note, money, oversold,
    rate_symbol, restate,
};
use chrono::{Datelike, Days, NaiveDate, Weekday};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const DEDUCTION: i64 = 2_500_000;

/// The estimate exists for one country, which the person names.
pub fn korea_only(country: Option<&str>) -> Result<(), String> {
    match country {
        Some(c) if c.eq_ignore_ascii_case("kr") => Ok(()),
        _ => Err("this estimate is for Korea only: add --country kr".into()),
    }
}

/// The trades of one brokerage account.
#[derive(Clone, Debug)]
pub struct Account {
    pub name: String,
    pub trades: Vec<Trade>,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub year: i32,
    pub accounts: Vec<Account>,
    /// Gains (or losses) in won from accounts that are not among these.
    pub other_gain: i64,
    /// Rows that could not be read; with any, there is no number.
    pub unreadable: Vec<String>,
}

/// What Yahoo quotes a crypto-asset in: `BTC-EUR`, `ETH-BTC`.
const CRYPTO_QUOTES: [&str; 16] = [
    "USD", "KRW", "EUR", "GBP", "JPY", "CNY", "HKD", "CAD", "AUD", "CHF", "SGD", "INR", "USDT",
    "USDC", "BTC", "ETH",
];

/// Why a symbol is not a foreign-listed share.
fn left_out(symbol: &str, series: Option<&Series>) -> Option<&'static str> {
    let crypto = series.is_some_and(|s| s.kind == "CRYPTOCURRENCY")
        || symbol
            .rsplit_once('-')
            .is_some_and(|(_, quote)| CRYPTO_QUOTES.contains(&quote));
    let ends = |suffixes: &[&str]| suffixes.iter().any(|s| symbol.ends_with(s));
    if ends(&[".KS", ".KQ", ".KN"]) {
        Some("listed in Korea")
    } else if ends(&["=X"]) {
        Some("a currency")
    } else if ends(&["=F"]) || symbol.starts_with('^') {
        Some("not a share")
    } else if crypto {
        Some("a crypto-asset")
    } else {
        None
    }
}

/// Families that are only ETNs. Yahoo can cut "ETN" off a name (FNGU is "MicroSectors FANG+ 3X
/// Leveraged"), so the family says it too.
const ETN_FAMILIES: [&str; 3] = ["MICROSECTORS", "IPATH", "ETRACS"];

/// An ETN's gain might be dividend income instead: it stays in the total, as brokers report it,
/// and is named.
fn is_etn(series: &Series) -> bool {
    let name = series.name.to_uppercase();
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|word| word == "ETN" || word == "ETNS" || ETN_FAMILIES.contains(&word))
}

/// Said once when a fund was sold: Yahoo gives no legal form, so none is singled out.
pub const OTHER_FUNDS: &str = "A fund that is not a company-type fund (a trust or partnership, say) may also be taxed as dividend income: ask your broker about the funds you sold.";

impl Input {
    pub fn first_day(&self) -> Option<NaiveDate> {
        let trades = self.accounts.iter().flat_map(|a| &a.trades);
        trades.map(|t| t.date).min()
    }

    fn symbols(&self) -> BTreeSet<String> {
        self.accounts
            .iter()
            .flat_map(|a| &a.trades)
            .filter(|t| left_out(&t.symbol, None).is_none())
            .map(|t| t.symbol.clone())
            .collect()
    }

    /// Every history the estimate needs.
    pub fn market<E>(
        &self,
        fetch: impl FnMut(&str) -> Result<Option<Series>, E>,
    ) -> Result<Market, E> {
        gather(&self.symbols(), "KRW", &BTreeSet::new(), fetch)
    }

    /// Fetch the listing charts together, then exchange rates into won.
    pub fn market_batched<E>(
        &self,
        fetch: impl FnMut(&BTreeSet<String>) -> Result<Market, E>,
    ) -> Result<Market, E> {
        gather_charts(&self.symbols(), "KRW", &BTreeSet::new(), fetch)
    }
}

fn weekday(date: NaiveDate) -> bool {
    !matches!(date.weekday(), Weekday::Sat | Weekday::Sun)
        && !(date.month() == 1 && date.day() == 1)
}

/// The next day the exchange trades: a weekday its history does not skip.
fn next_trading_day(mut date: NaiveDate, series: Option<&Series>) -> NaiveDate {
    loop {
        let Some(next) = date.succ_opt() else {
            return date;
        };
        date = next;
        // A holiday is a day without a close while a later one of the same week has one.
        let holiday = series.is_some_and(|s| {
            let soon = date + Days::new(5);
            !s.close.contains_key(&date)
                && s.close.range(date..=soon).next().is_some()
                && s.close
                    .range(..date)
                    .next_back()
                    .is_some_and(|(d, _)| *d + Days::new(5) >= date)
        });
        let christmas = date.month() == 12 && date.day() == 25;
        if weekday(date) && !holiday && !christmas {
            return date;
        }
    }
}

/// The day the money settles at a Korean broker. In the US and Canada that is the first Korean
/// working day after the exchange's own settlement (one day after the trade since late May 2024,
/// two before); elsewhere it is the second trading day.
pub fn settlement(symbol: &str, trade: NaiveDate, series: Option<&Series>) -> NaiveDate {
    let canada = [".TO", ".V", ".NE", ".CN"]
        .iter()
        .any(|s| symbol.ends_with(s));
    let america = canada || !symbol.contains('.');
    let shorter = NaiveDate::from_ymd_opt(2024, 5, if canada { 27 } else { 28 });
    let lag = if america && shorter.is_some_and(|d| trade >= d) {
        1
    } else {
        2
    };
    let mut date = trade;
    for _ in 0..lag {
        date = next_trading_day(date, series);
    }
    if america {
        date = next_trading_day(date, None);
    }
    date
}

/// Won for one unit, standing in for the base rate of `date`: that rate is averaged from the
/// previous working day's trading, so Yahoo's close of the day before is taken.
fn won(currency: &str, date: NaiveDate, market: &Market) -> Option<(f64, NaiveDate)> {
    if currency == "KRW" {
        return Some((1.0, date));
    }
    let part = match currency {
        "GBp" | "GBX" | "ZAc" | "ILA" => 0.01,
        _ => 1.0,
    };
    let series = market.get(&rate_symbol(currency, "KRW"))?;
    let (day, rate) = series.close.range(..date).next_back()?;
    // A settlement still ahead gets the latest rate, however far off.
    let reached = series.close.range(date..).next().is_some();
    if reached && (date - *day).num_days() > crate::returns::STALE_DAYS {
        return None;
    }
    Some((rate * part, *day))
}

#[derive(Clone, Copy, Debug, Default)]
struct Lot {
    shares: f64,
    /// Price paid in won.
    cost: f64,
    fee: f64,
}

impl Lot {
    /// Takes `shares` out, with their part of the cost and fee.
    fn take(&mut self, shares: f64) -> Lot {
        let part = if self.shares > 0.0 {
            (shares / self.shares).min(1.0)
        } else {
            0.0
        };
        let taken = Lot {
            shares,
            cost: self.cost * part,
            fee: self.fee * part,
        };
        self.shares -= shares;
        self.cost -= taken.cost;
        self.fee -= taken.fee;
        taken
    }
}

/// The year's sales of one symbol in one account.
#[derive(Clone, Debug, Serialize)]
pub struct Row {
    pub account: String,
    pub symbol: String,
    pub shares_sold: f64,
    pub proceeds: i64,
    pub fifo_cost: i64,
    pub fifo_fees: i64,
    pub fifo_gain: i64,
    pub average_cost: i64,
    pub average_fees: i64,
    pub average_gain: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Totals {
    /// All sales and `other_gain`, netted.
    pub net_gain: i64,
    pub deduction_used: i64,
    pub deduction_unused: i64,
    pub taxable: i64,
    pub income_tax: i64,
    pub local_tax: i64,
    pub tax: i64,
}

impl Totals {
    pub fn new(net_gain: i64) -> Self {
        let deduction_used = net_gain.clamp(0, DEDUCTION);
        let taxable = (net_gain - DEDUCTION).max(0);
        // 20% and a tenth of that, each cut below ten won.
        let income_tax = taxable / 5 / 10 * 10;
        let local_tax = income_tax / 10 / 10 * 10;
        Self {
            net_gain,
            deduction_used,
            deduction_unused: DEDUCTION - deduction_used,
            taxable,
            income_tax,
            local_tax,
            tax: income_tax + local_tax,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub year: i32,
    pub accounts: Vec<String>,
    pub sales: Vec<Row>,
    pub other_gain: i64,
    /// Absent when something is missing.
    pub first_in_first_out: Option<Totals>,
    pub moving_average: Option<Totals>,
    pub left_out: Vec<String>,
    /// Counted, but perhaps dividend income: the ETNs sold.
    pub ask_broker: Vec<String>,
    /// A fund other than those was sold, so the general warning about funds is due.
    pub sold_funds: bool,
    /// Sold in the year, settled in the next: counted there.
    pub settles_next_year: Vec<String>,
    pub missing: Vec<String>,
    pub notes: Vec<String>,
    pub assumptions: String,
}

pub fn estimate(input: &Input, market: &Market) -> Report {
    let mut report = Report {
        year: input.year,
        accounts: input.accounts.iter().map(|a| a.name.clone()).collect(),
        sales: Vec::new(),
        other_gain: input.other_gain,
        first_in_first_out: None,
        moving_average: None,
        left_out: Vec::new(),
        ask_broker: Vec::new(),
        sold_funds: false,
        settles_next_year: Vec::new(),
        missing: input.unreadable.clone(),
        notes: Vec::new(),
        assumptions: "Assumes a resident individual, not a large shareholder: 22% of the year's net gain above 2,500,000 won; sales counted by Korean settlement day; Yahoo's close of the day before settlement stands in for the official base rate; trade commissions are the only costs; shares received as a gift from family are not recognised (sold within a year they take the giver's cost); rows are dated on the exchange's trade day; of Korean holidays only 1 January is known; RIA and other reliefs, foreign tax and dividends are not counted.".into(),
    };
    let mut excluded = BTreeSet::new();
    let mut unsettled_rate = false;
    let mut kept = Vec::new();
    for account in &input.accounts {
        let mut trades = Vec::new();
        for trade in &account.trades {
            match left_out(&trade.symbol, market.get(&trade.symbol)) {
                Some(why) => {
                    excluded.insert(format!("{} ({why})", trade.symbol));
                }
                None => trades.push(trade.clone()),
            }
        }
        let restated = restate(&trades, market);
        kept.extend(restated.kept);
        let rows = restated.rows;
        for (symbol, count) in restated.counted {
            report.notes.push(format!(
                "{}: {symbol}: rows from before a split, counted in today's shares: {count}",
                account.name
            ));
        }
        for why in oversold(&rows) {
            report.missing.push(format!("{}: {why}", account.name));
        }
        let mut by_symbol: BTreeMap<&str, Vec<&Trade>> = BTreeMap::new();
        for row in &rows {
            by_symbol.entry(&row.symbol).or_default().push(row);
        }
        for (symbol, rows) in by_symbol {
            let series = market.get(symbol);
            let Some(currency) = currency_of(symbol, market) else {
                report.missing.push(format!(
                    "the currency of {symbol} is unknown: no Yahoo history"
                ));
                continue;
            };
            let mut lots: Vec<Lot> = Vec::new();
            let mut pool = Lot::default();
            let (mut sold, mut proceeds) = (0.0, 0.0);
            let (mut fifo, mut average) = (Lot::default(), Lot::default());
            for row in rows {
                let day = settlement(symbol, row.date, series);
                let Some((rate, rate_day)) = won(&currency, day, market) else {
                    report.missing.push(format!(
                        "no exchange rate {} before {day}",
                        rate_symbol(&currency, "KRW")
                    ));
                    continue;
                };
                let value = row.quantity * row.price * rate;
                let fee = row.fee * rate;
                if row.buy {
                    lots.push(Lot {
                        shares: row.quantity,
                        cost: value,
                        fee,
                    });
                    pool.shares += row.quantity;
                    pool.cost += value;
                    pool.fee += fee;
                    continue;
                }
                let counted = day.year() == input.year;
                if !counted && row.date.year() == input.year && day.year() > input.year {
                    report.settles_next_year.push(format!(
                        "{}: {symbol} sold {} settles {day}",
                        account.name, row.date
                    ));
                }
                let by_average = pool.take(row.quantity);
                let mut left = row.quantity;
                let mut by_order = Lot::default();
                for lot in &mut lots {
                    let shares = left.min(lot.shares);
                    if shares <= 0.0 {
                        continue;
                    }
                    let taken = lot.take(shares);
                    by_order.cost += taken.cost;
                    by_order.fee += taken.fee;
                    left -= shares;
                }
                if !counted {
                    continue;
                }
                unsettled_rate |= (day - rate_day).num_days() > 4;
                sold += row.quantity;
                proceeds += value;
                fifo.cost += by_order.cost;
                fifo.fee += by_order.fee + fee;
                average.cost += by_average.cost;
                average.fee += by_average.fee + fee;
            }
            if sold > 0.0 {
                let whole = |x: f64| x.round() as i64;
                let proceeds = whole(proceeds);
                report.sales.push(Row {
                    account: account.name.clone(),
                    symbol: symbol.to_owned(),
                    shares_sold: sold,
                    proceeds,
                    fifo_cost: whole(fifo.cost),
                    fifo_fees: whole(fifo.fee),
                    fifo_gain: proceeds - whole(fifo.cost) - whole(fifo.fee),
                    average_cost: whole(average.cost),
                    average_fees: whole(average.fee),
                    average_gain: proceeds - whole(average.cost) - whole(average.fee),
                });
                if series.is_none() {
                    report.notes.push(format!(
                        "{symbol}: Yahoo has no history; taken as a US share in USD with no split since"
                    ));
                }
            }
        }
    }
    report.left_out = excluded.into_iter().collect();
    report.notes.extend(kept_note(&kept));
    let sold: BTreeSet<&str> = report.sales.iter().map(|r| r.symbol.as_str()).collect();
    for symbol in sold {
        let Some(series) = market.get(symbol) else {
            continue;
        };
        if is_etn(series) {
            report.ask_broker.push(format!("{symbol} (ETN)"));
        } else if matches!(series.kind.as_str(), "ETF" | "MUTUALFUND") {
            report.sold_funds = true;
        }
    }
    if unsettled_rate {
        report
            .notes
            .push("a settlement is still ahead: the latest exchange rate was used".into());
    }
    report.missing.dedup();
    if report.missing.is_empty() {
        let net = |gain: fn(&Row) -> i64| {
            Totals::new(report.sales.iter().map(gain).sum::<i64>() + input.other_gain)
        };
        report.first_in_first_out = Some(net(|r| r.fifo_gain));
        report.moving_average = Some(net(|r| r.average_gain));
    }
    report
}

fn won_text(amount: i64) -> String {
    money(amount as f64, "KRW")
}

impl Report {
    /// The two methods give different figures.
    pub fn methods_differ(&self) -> bool {
        self.first_in_first_out != self.moving_average
    }

    /// The report for people.
    pub fn lines(&self) -> Vec<String> {
        let mut out = vec![format!(
            "Estimate: Korean capital-gains tax on foreign-listed shares settled in {} (won)",
            self.year
        )];
        out.push(format!(
            "Accounts counted: {}. Accounts not named here are missing; one person has one 2,500,000 deduction for all of them.",
            self.accounts.join(", ")
        ));
        for why in &self.missing {
            out.push(format!("No number. Missing: {why}"));
        }
        let differ = self.sales.iter().any(|r| r.fifo_gain != r.average_gain);
        for row in &self.sales {
            let gain = if differ {
                format!(
                    "gain first-in-first-out {}  moving average {}",
                    won_text(row.fifo_gain),
                    won_text(row.average_gain)
                )
            } else {
                format!(
                    "cost {}  fees {}  gain {}",
                    won_text(row.fifo_cost),
                    won_text(row.fifo_fees),
                    won_text(row.fifo_gain)
                )
            };
            out.push(format!(
                "  {}  {}  sold {}  proceeds {}  {gain}",
                row.account,
                row.symbol,
                (row.shares_sold * 1e4).round() / 1e4,
                won_text(row.proceeds)
            ));
        }
        if let (Some(fifo), Some(average)) = (self.first_in_first_out, self.moving_average) {
            if self.sales.is_empty() {
                out.push("No sale of a foreign-listed share settles in this year.".into());
            }
            let differ = self.methods_differ();
            let both = |name: &str, value: fn(&Totals) -> i64| {
                if differ {
                    format!(
                        "{name:<22}{:>16}{:>18}",
                        won_text(value(&fifo)),
                        won_text(value(&average))
                    )
                } else {
                    format!("{name:<22}{:>16}", won_text(value(&fifo)))
                }
            };
            if differ {
                out.push(format!(
                    "{:<22}{:>16}{:>18}",
                    "", "first in first out", "moving average"
                ));
            }
            if self.other_gain != 0 {
                out.push(format!(
                    "other gain you gave: {}",
                    won_text(self.other_gain)
                ));
            }
            out.push(both("net gain", |t| t.net_gain));
            out.push(both("deduction used", |t| t.deduction_used));
            out.push(both("deduction unused", |t| t.deduction_unused));
            out.push(both("taxable", |t| t.taxable));
            out.push(both("income tax 20%", |t| t.income_tax));
            out.push(both("local tax 2%", |t| t.local_tax));
            out.push(both("estimated tax", |t| t.tax));
            if differ {
                out.push(
                    "Brokers use one method or the other; see your broker's statement.".into(),
                );
            }
        }
        if !self.left_out.is_empty() {
            out.push(format!("Left out: {}", self.left_out.join(", ")));
        }
        if !self.ask_broker.is_empty() {
            out.push(format!(
                "Counted above, but an ETN's gain may be taxed as dividend income; ask your broker: {}",
                self.ask_broker.join(", ")
            ));
        }
        if self.sold_funds {
            out.push(OTHER_FUNDS.to_owned());
        }
        for sale in &self.settles_next_year {
            out.push(format!("Not in {}: {sale}", self.year));
        }
        for note in &self.notes {
            out.push(format!("note: {note}"));
        }
        out.push(self.assumptions.clone());
        out.push("An estimate, not advice or a tax filing.".into());
        out
    }
}
