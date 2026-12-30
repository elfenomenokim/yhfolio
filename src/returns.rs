//! What a portfolio really returned: money-weighted rates from the recorded trades, daily closes
//! and dividends, beside the same money in an index fund. Nothing here reads the network.
//!
//! Share counts are put on today's basis. Yahoo restates the rows of a position that was open at a
//! split and leaves those of a position closed before it: each row's price is held against the
//! split-adjusted close of its day to tell which.

use chrono::{DateTime, Datelike, NaiveDate};
use chrono_tz::Tz;
use serde::Serialize;
use serde_json::Value;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

/// An older close than this does not stand for a day.
pub const STALE_DAYS: i64 = 14;
pub const US_INDEX: &str = "SPY";
pub const KOREA_INDEX: &str = "069500.KS";
const SMALL: f64 = 1e-6;

/// Daily history of one symbol or exchange rate, as Yahoo's chart gives it.
#[derive(Clone, Debug, Default)]
pub struct Series {
    pub currency: String,
    /// Adjusted for splits, not for dividends.
    pub close: BTreeMap<NaiveDate, f64>,
    /// Adjusted for splits and dividends.
    pub adjusted: BTreeMap<NaiveDate, f64>,
    /// The day's low and high, adjusted for splits.
    pub range: BTreeMap<NaiveDate, (f64, f64)>,
    /// Yahoo's name and `instrumentType` of the listing.
    pub name: String,
    pub kind: String,
    /// New shares for one old share, on the day it takes effect.
    pub splits: Vec<(NaiveDate, f64)>,
    /// Ex-date and amount per share of today.
    pub dividends: Vec<(NaiveDate, f64)>,
}

/// Histories by symbol, exchange rates (`KRW=X`) among them.
pub type Market = BTreeMap<String, Series>;

impl Series {
    /// Reads a `/v8/finance/chart` answer asked with `interval=1d&events=div,splits`.
    pub fn from_chart(doc: &Value) -> Result<Self, String> {
        let result = &doc["chart"]["result"][0];
        let meta = &result["meta"];
        let currency = meta["currency"]
            .as_str()
            .ok_or("the chart answer has no currency")?
            .to_owned();
        let zone: Tz = meta["exchangeTimezoneName"]
            .as_str()
            .and_then(|z| z.parse().ok())
            .unwrap_or(chrono_tz::UTC);
        let day = |stamp: &Value| {
            let at = DateTime::from_timestamp(stamp.as_i64()?, 0)?;
            Some(at.with_timezone(&zone).date_naive())
        };
        let text = |name: &str| meta[name].as_str().unwrap_or("").to_owned();
        let long = text("longName");
        let mut series = Self {
            currency,
            name: if long.is_empty() {
                text("shortName")
            } else {
                long
            },
            kind: text("instrumentType"),
            ..Self::default()
        };
        let quote = &result["indicators"]["quote"][0];
        let closes = &quote["close"];
        let adjusted = &result["indicators"]["adjclose"][0]["adjclose"];
        for (i, stamp) in result["timestamp"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(date) = day(stamp) else { continue };
            let Some(close) = closes[i].as_f64().filter(|c| *c > 0.0) else {
                continue;
            };
            series.close.insert(date, close);
            let price = |name: &str| quote[name][i].as_f64().filter(|p| *p > 0.0);
            if let (Some(low), Some(high)) = (price("low"), price("high")) {
                series.range.insert(date, (low.min(close), high.max(close)));
            }
            let after_dividends = adjusted[i].as_f64().filter(|c| *c > 0.0);
            series
                .adjusted
                .insert(date, after_dividends.unwrap_or(close));
        }
        let events = |name: &str| {
            let map = result["events"][name].as_object();
            map.into_iter().flat_map(|m| m.values())
        };
        for split in events("splits") {
            let (new, old) = (split["numerator"].as_f64(), split["denominator"].as_f64());
            if let (Some(date), Some(new), Some(old)) = (day(&split["date"]), new, old)
                && new > 0.0
                && old > 0.0
            {
                series.splits.push((date, new / old));
            }
        }
        for dividend in events("dividends") {
            if let (Some(date), Some(amount)) =
                (day(&dividend["date"]), dividend["amount"].as_f64())
            {
                series.dividends.push((date, amount));
            }
        }
        series.splits.sort_by_key(|s| s.0);
        series.dividends.sort_by_key(|d| d.0);
        Ok(series)
    }
}

/// The last value on or before `date`, if it is recent enough to stand for it.
pub fn on(values: &BTreeMap<NaiveDate, f64>, date: NaiveDate) -> Option<f64> {
    let (found, value) = values.range(..=date).next_back()?;
    ((date - *found).num_days() <= STALE_DAYS).then_some(*value)
}

/// Pence, cents and agorot are a hundredth of the currency that has a rate.
fn unit(currency: &str) -> (&str, f64) {
    match currency {
        "GBp" | "GBX" => ("GBP", 0.01),
        "ZAc" => ("ZAR", 0.01),
        "ILA" => ("ILS", 0.01),
        other => (other, 1.0),
    }
}

/// Yahoo's symbol for the price of one `from` in `to`.
pub fn rate_symbol(from: &str, to: &str) -> String {
    match unit(from).0 {
        "USD" => format!("{to}=X"),
        from => format!("{from}{to}=X"),
    }
}

/// The listing currency. A plain ticker Yahoo no longer serves is taken as a US share.
pub fn currency_of(symbol: &str, market: &Market) -> Option<String> {
    match market.get(symbol) {
        Some(series) => Some(series.currency.clone()),
        None => (!symbol.contains(['.', '=', '^'])).then(|| "USD".to_owned()),
    }
}

/// Fetches every symbol, then the rates from each currency into `base`. `fetch` answers
/// `Ok(None)` for a symbol Yahoo does not serve and `Err` to stop everything.
pub fn gather<E>(
    symbols: &BTreeSet<String>,
    base: &str,
    other_currencies: &BTreeSet<String>,
    mut fetch: impl FnMut(&str) -> Result<Option<Series>, E>,
) -> Result<Market, E> {
    gather_charts(symbols, base, other_currencies, |symbols| {
        let mut market = Market::new();
        for symbol in symbols {
            if let Some(series) = fetch(symbol)? {
                market.insert(symbol.clone(), series);
            }
        }
        Ok(market)
    })
}

pub(crate) fn gather_charts<E>(
    symbols: &BTreeSet<String>,
    base: &str,
    other_currencies: &BTreeSet<String>,
    mut fetch: impl FnMut(&BTreeSet<String>) -> Result<Market, E>,
) -> Result<Market, E> {
    let mut market = fetch(symbols)?;
    let mut currencies = other_currencies.clone();
    currencies.extend(symbols.iter().filter_map(|s| currency_of(s, &market)));
    let rates: BTreeSet<String> = currencies
        .iter()
        .filter(|c| *c != base && unit(c).0 != base)
        .map(|c| rate_symbol(c, base))
        .collect();
    let rates = rates.difference(symbols).cloned().collect();
    market.extend(fetch(&rates)?);
    Ok(market)
}

/// One recorded fill.
#[derive(Clone, Debug)]
pub struct Trade {
    pub date: NaiveDate,
    pub symbol: String,
    pub buy: bool,
    pub quantity: f64,
    pub price: f64,
    pub fee: f64,
}

fn date_of(text: Option<&str>) -> Option<NaiveDate> {
    let text = text?;
    NaiveDate::parse_from_str(text, "%Y%m%d")
        .or_else(|_| NaiveDate::parse_from_str(text, "%Y-%m-%d"))
        .ok()
}

impl Trade {
    /// From a Yahoo row. The error names what the row lacks.
    pub fn new(
        date: Option<&str>,
        kind: Option<&str>,
        symbol: Option<&str>,
        quantity: Option<f64>,
        price: Option<f64>,
        fee: Option<f64>,
    ) -> Result<Self, String> {
        let name = format!(
            "{} of {}",
            symbol.unwrap_or("a row without a symbol"),
            date.unwrap_or("an unknown day")
        );
        let lacks = |what: &str| format!("the trade {name} has no {what}");
        Ok(Self {
            date: date_of(date).ok_or_else(|| lacks("date"))?,
            symbol: symbol.ok_or_else(|| lacks("symbol"))?.to_owned(),
            buy: match kind {
                Some("BUY") => true,
                Some("SELL") => false,
                _ => return Err(lacks("buy or sell type")),
            },
            quantity: quantity
                .filter(|q| *q > 0.0)
                .ok_or_else(|| lacks("share count"))?,
            price: price.filter(|p| *p > 0.0).ok_or_else(|| lacks("price"))?,
            fee: fee.unwrap_or(0.0),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CashKind {
    Deposit,
    Withdrawal,
    Fee,
    Income,
}

/// One cash row of a portfolio.
#[derive(Clone, Debug)]
pub struct Cash {
    pub date: NaiveDate,
    pub kind: CashKind,
    pub amount: f64,
    pub currency: String,
}

impl Cash {
    pub fn new(
        date: Option<&str>,
        kind: Option<&str>,
        amount: Option<f64>,
        currency: &str,
    ) -> Result<Self, String> {
        let lacks = |what: &str| {
            format!(
                "the cash entry of {} has no {what}",
                date.unwrap_or("an unknown day")
            )
        };
        Ok(Self {
            date: date_of(date).ok_or_else(|| lacks("date"))?,
            kind: match kind {
                Some("DEPOSIT") => CashKind::Deposit,
                Some("WITHDRAWAL") => CashKind::Withdrawal,
                Some("FEE") => CashKind::Fee,
                Some("INCOME") => CashKind::Income,
                _ => return Err(lacks("known type")),
            },
            amount: amount.ok_or_else(|| lacks("amount"))?,
            currency: currency.to_owned(),
        })
    }
}

/// A ratio a share split can have: n for 1, 1 for n, or two numbers up to ten (3 for 2). Yahoo
/// also lists the price adjustment of a spin-off as a split (GE: 1281 for 1000), which changes no
/// share count.
pub fn share_split(ratio: f64) -> bool {
    let whole = |x: f64| x >= 0.5 && (x - x.round()).abs() < 1e-9;
    whole(ratio)
        || whole(1.0 / ratio)
        || (2..=10).any(|below| {
            let above = ratio * f64::from(below);
            whole(above) && above.round() <= 10.0
        })
}

/// One way a row's price may stand against the chart.
#[derive(Clone, Copy)]
struct Basis {
    /// The row's price over the chart's close.
    price: f64,
    /// Today's shares for one recorded share.
    shares: f64,
    /// How many of the later share splits `shares` includes, the latest first.
    splits: usize,
    /// The price still has the spin-off adjustments the chart has taken out.
    as_traded: bool,
}

/// The bases the price of a row allows. `later` are the splits after its day.
fn allowed(
    price: f64,
    close: f64,
    (low, high): (f64, f64),
    later: &[(NaiveDate, f64)],
) -> Vec<Basis> {
    let spun: f64 = later
        .iter()
        .filter(|s| !share_split(s.1))
        .map(|s| s.1)
        .product();
    // A row may be as traded, or already rewritten for some of the earlier splits.
    let mut shares = vec![1.0];
    for (_, ratio) in later.iter().rev().filter(|s| share_split(s.1)) {
        shares.push(shares[shares.len() - 1] * ratio);
    }
    let mut bases = Vec::new();
    for (splits, &shares) in shares.iter().enumerate() {
        let basis = |price, as_traded| Basis {
            price,
            shares,
            splits,
            as_traded,
        };
        bases.push(basis(shares, false));
        if spun != 1.0 {
            bases.push(basis(shares * spun, true));
        }
    }
    let within = |b: &Basis| {
        let at = price / b.price;
        at >= low * (1.0 - 1e-6) && at <= high * (1.0 + 1e-6)
    };
    let fitting: Vec<Basis> = bases.iter().copied().filter(within).collect();
    if !fitting.is_empty() {
        return fitting;
    }
    // Outside the day's prices under every basis: the nearest, and any the day cannot part from it.
    let distance = |b: &Basis| (price / (close * b.price)).ln().abs();
    let Some(best) = bases
        .iter()
        .copied()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
    else {
        return bases;
    };
    let width = (high / low).ln() + 1e-9;
    bases.retain(|b| (b.price / best.price).ln().abs() <= width);
    bases
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// Rows in today's shares, and what was not taken from the listed splits.
#[derive(Clone, Debug, Default)]
pub struct Restated {
    /// Buys before sales of the same day.
    pub rows: Vec<Trade>,
    /// Today's shares for one recorded share, in the order the trades were given.
    pub factors: Vec<f64>,
    /// How many rows were counted in today's shares, by symbol.
    pub counted: BTreeMap<String, usize>,
    /// Listed splits left out of share counts: a spin-off, or a ratio the price cannot tell.
    pub kept: Vec<(String, NaiveDate, f64)>,
    /// Spin-off adjustments by symbol where the rows carry the price as traded.
    pub adjustments: BTreeMap<String, Vec<(NaiveDate, f64)>>,
}

impl Restated {
    /// What the chart's close or dividend of `date` is multiplied by to be what it was then.
    pub fn scale(&self, symbol: &str, date: NaiveDate) -> f64 {
        let adjustments = self.adjustments.get(symbol).into_iter().flatten();
        adjustments.filter(|a| a.0 > date).map(|a| a.1).product()
    }
}

/// One note naming the splits left out, if any.
pub fn kept_note(kept: &[(String, NaiveDate, f64)]) -> Option<String> {
    let named: BTreeSet<String> = kept
        .iter()
        .map(|(symbol, date, ratio)| {
            let round = |x: f64| (x * 1e4).round() / 1e4;
            let ratio = if *ratio >= 1.0 {
                format!("{} for 1", round(*ratio))
            } else {
                format!("1 for {}", round(1.0 / ratio))
            };
            format!("{symbol} {date} ({ratio})")
        })
        .collect();
    (!named.is_empty()).then(|| {
        format!(
            "share counts are as recorded across these listed splits (a spin-off, or a ratio the price cannot tell); check them with your broker: {}",
            named.into_iter().collect::<Vec<_>>().join(", ")
        )
    })
}

/// Rows before the same splits: where each was given, and the bases its price allows.
type Read = Vec<(usize, Vec<Basis>)>;

/// Counts every row in today's shares, told by its price. The rows of one call are one portfolio's:
/// where a price alone allows two share counts, the symbol's other rows before the same splits
/// decide, and failing that the row stays as recorded.
pub fn restate(trades: &[Trade], market: &Market) -> Restated {
    let mut found = Restated {
        factors: vec![1.0; trades.len()],
        ..Restated::default()
    };
    // Rows of one symbol before the same splits.
    let mut groups: BTreeMap<(&str, usize), Read> = BTreeMap::new();
    for (at, row) in trades.iter().enumerate() {
        let Some(series) = market.get(&row.symbol) else {
            continue;
        };
        let Some(close) = on(&series.close, row.date) else {
            continue;
        };
        let first = series.splits.partition_point(|s| s.0 <= row.date);
        if first == series.splits.len() {
            continue;
        }
        let range = series
            .range
            .range(..=row.date)
            .next_back()
            .filter(|(day, _)| (row.date - **day).num_days() <= STALE_DAYS)
            .map_or((close, close), |(_, range)| *range);
        let bases = allowed(row.price, close, range, &series.splits[first..]);
        groups
            .entry((row.symbol.as_str(), first))
            .or_default()
            .push((at, bases));
    }
    // Whether each spin-off adjustment was seen in a price, and seen taken out of one.
    let mut spins: BTreeMap<(&str, NaiveDate), (f64, bool, bool)> = BTreeMap::new();
    for ((symbol, first), rows) in &groups {
        let later = &market[*symbol].splits[*first..];
        let one = |bases: &[Basis]| {
            let shares = bases.first()?.shares;
            bases
                .iter()
                .all(|b| same(b.shares, shares))
                .then_some(shares)
        };
        let has = |bases: &[Basis], shares: f64| bases.iter().any(|b| same(b.shares, shares));
        let mut clear: Vec<f64> = rows.iter().filter_map(|(_, b)| one(b)).collect();
        clear.dedup_by(|a, b| same(*a, *b));
        let common: Vec<f64> = rows.first().map_or_else(Vec::new, |(_, first)| {
            let mut shares: Vec<f64> = first.iter().map(|b| b.shares).collect();
            shares.retain(|s| rows.iter().all(|(_, b)| has(b, *s)));
            shares.dedup_by(|a, b| same(*a, *b));
            shares
        });
        for (at, bases) in rows {
            let agreed = |choice: &[f64]| match choice {
                [shares] if has(bases, *shares) => Some(*shares),
                _ => None,
            };
            let chosen = one(bases)
                .or_else(|| agreed(&clear))
                .or_else(|| agreed(&common));
            if chosen.is_none() {
                let open = bases.iter().map(|b| b.splits).max().unwrap_or(0);
                for (date, ratio) in later.iter().rev().filter(|s| share_split(s.1)).take(open) {
                    found.kept.push(((*symbol).to_owned(), *date, *ratio));
                }
            }
            found.factors[*at] = chosen.unwrap_or(1.0);
            let traded = bases.iter().all(|b| b.as_traded);
            let taken_out = bases.iter().all(|b| !b.as_traded);
            for (date, ratio) in later.iter().filter(|s| !share_split(s.1)) {
                found.kept.push(((*symbol).to_owned(), *date, *ratio));
                let seen = spins
                    .entry((symbol, *date))
                    .or_insert((*ratio, false, false));
                seen.1 |= traded;
                seen.2 |= taken_out;
            }
        }
    }
    for ((symbol, date), (ratio, traded, taken_out)) in spins {
        if traded && !taken_out {
            let of_symbol = found.adjustments.entry(symbol.to_owned()).or_default();
            of_symbol.push((date, ratio));
        }
    }
    found.kept.sort_by(|a, b| (&a.0, a.1).cmp(&(&b.0, b.1)));
    found.kept.dedup_by(|a, b| (&a.0, a.1) == (&b.0, b.1));
    found.rows = trades.to_vec();
    for (row, &factor) in found.rows.iter_mut().zip(&found.factors) {
        if factor != 1.0 {
            row.quantity *= factor;
            row.price /= factor;
            *found.counted.entry(row.symbol.clone()).or_insert(0) += 1;
        }
    }
    // Buys before sales of the same day: the rows carry no time.
    found.rows.sort_by_key(|t| (t.date, !t.buy));
    found
}

/// Sales that are larger than the shares recorded before them. `rows` come from [`restate`].
pub fn oversold(rows: &[Trade]) -> Vec<String> {
    let mut held: BTreeMap<&str, f64> = BTreeMap::new();
    let mut found = Vec::new();
    for row in rows {
        let shares = held.entry(&row.symbol).or_insert(0.0);
        *shares += if row.buy { row.quantity } else { -row.quantity };
        if *shares < -SMALL * row.quantity.max(1.0) {
            found.push(format!(
                "{}: the sale of {} is larger than the shares recorded by then; record the missing buys",
                row.symbol, row.date
            ));
            *shares = 0.0;
        }
    }
    found
}

/// Why a flow list has no rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoRate {
    /// Money only went one way.
    OneWay,
    NoRoot,
    SeveralRoots,
    /// Everything happened on one day.
    NoTime,
}

impl NoRate {
    fn words(self) -> &'static str {
        match self {
            Self::OneWay => "money only went one way, so there is no rate",
            Self::NoRoot => "no rate fits these flows",
            Self::SeveralRoots => "more than one rate fits these flows",
            Self::NoTime => "everything happened on one day",
        }
    }
}

/// The money-weighted return over `from..to`, not annualised. Money put in is negative.
pub fn period_rate(
    flows: &[(NaiveDate, f64)],
    from: NaiveDate,
    to: NaiveDate,
) -> Result<f64, NoRate> {
    let days = (to - from).num_days();
    if days <= 0 {
        return Err(NoRate::NoTime);
    }
    if !flows.iter().any(|f| f.1 > 0.0) || !flows.iter().any(|f| f.1 < 0.0) {
        return Err(NoRate::OneWay);
    }
    let timed: Vec<(f64, f64)> = flows
        .iter()
        .map(|(date, amount)| ((*date - from).num_days() as f64 / days as f64, *amount))
        .collect();
    // y is ln(1 + return over the whole period), so no exponent can overflow.
    let value = |y: f64| timed.iter().map(|(t, a)| a * (-y * t).exp()).sum::<f64>();
    let at = |step: i32| f64::from(step) / 200.0;
    let mut roots = Vec::new();
    let mut before = value(at(-4000));
    for step in -3999..=4000 {
        let here = value(at(step));
        if before != 0.0 && (here == 0.0 || (before < 0.0) != (here < 0.0)) {
            let (mut low, mut high) = (at(step - 1), at(step));
            for _ in 0..80 {
                let middle = (low + high) / 2.0;
                if (value(middle) < 0.0) == (before < 0.0) {
                    low = middle;
                } else {
                    high = middle;
                }
            }
            roots.push((low + high) / 2.0);
        }
        before = here;
    }
    match roots[..] {
        [y] => Ok(y.exp_m1()),
        [] => Err(NoRate::NoRoot),
        _ => Err(NoRate::SeveralRoots),
    }
}

/// The yearly rate of dated flows, as a spreadsheet's XIRR: actual days over 365.
pub fn xirr(flows: &[(NaiveDate, f64)]) -> Result<f64, NoRate> {
    let from = flows.iter().map(|f| f.0).min().ok_or(NoRate::OneWay)?;
    let to = flows.iter().map(|f| f.0).max().ok_or(NoRate::OneWay)?;
    let whole = period_rate(flows, from, to)?;
    Ok(yearly(whole, (to - from).num_days()))
}

fn yearly(whole: f64, days: i64) -> f64 {
    (whole.ln_1p() * 365.0 / days as f64).exp_m1()
}

/// The market a stock's money is in: that of what it tracks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Korea,
    Us,
    Other,
    /// Bonds, gold, crypto and the like: they do not count towards a majority.
    NotStock,
}

impl Region {
    /// What `risk` and `returns` go by. `listing` is the exchange time zone of the underlying's
    /// chart; `korea` says the holding is its own underlying and Korean-listed.
    pub(crate) fn of(underlying: &str, listing: Option<&str>, korea: bool) -> Self {
        if underlying.ends_with(".KS")
            || underlying.ends_with(".KQ")
            || korea
            || listing == Some("Asia/Seoul")
        {
            Self::Korea
        } else if matches!(
            listing,
            Some("America/New_York" | "America/Chicago" | "America/Denver" | "America/Los_Angeles")
        ) || matches!(underlying, "SPY" | "QQQ")
        {
            Self::Us
        } else {
            Self::Other
        }
    }

    /// The listing alone, for a symbol nothing more is known about.
    fn listed(symbol: &str) -> Self {
        if symbol.ends_with(".KS") || symbol.ends_with(".KQ") {
            Self::Korea
        } else if symbol.contains('.') {
            Self::Other
        } else {
            Self::Us
        }
    }

    /// The market holding more than half of `all`, Korea or the US.
    pub(crate) fn majority(korea: f64, us: f64, all: f64) -> Option<Self> {
        if korea > all / 2.0 {
            Some(Self::Korea)
        } else if us > all / 2.0 {
            Some(Self::Us)
        } else {
            None
        }
    }
}

/// Why the report compares with its index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// The person named it.
    Chosen,
    Korea,
    Us,
    #[default]
    NoMajority,
}

impl Why {
    fn words(self) -> &'static str {
        match self {
            Self::Chosen => "you chose it",
            Self::Korea => "more than half of the money put into stocks tracks the Korean market",
            Self::Us => "more than half of the money put into stocks tracks the US market",
            Self::NoMajority => {
                "no US or Korean majority in the money put into stocks, so the default"
            }
        }
    }
}

/// What the report is made from.
#[derive(Clone, Debug)]
pub struct Input {
    /// The portfolio's currency; every amount in the report is in it.
    pub currency: String,
    pub trades: Vec<Trade>,
    pub cash: Vec<Cash>,
    /// Yahoo's cash balance and its currency, when it shows one.
    pub balance: Option<(f64, String)>,
    /// Trades move the cash balance (`cash_performance` is `AUTO`).
    pub trades_move_cash: bool,
    pub today: NaiveDate,
    /// Only this calendar year.
    pub year: Option<i32>,
    /// Rows that could not be read; with any, there is no number.
    pub unreadable: Vec<String>,
    /// The symbol the person chose to compare with.
    pub benchmark: Option<String>,
    /// What traded symbols track; one not named here goes by its listing.
    pub tracks: BTreeMap<String, Region>,
}

impl Input {
    fn region(&self, symbol: &str) -> Region {
        let known = self.tracks.get(symbol).copied();
        known.unwrap_or_else(|| Region::listed(symbol))
    }

    /// The indexes the comparison can fall on: the histories to fetch for it.
    pub fn indexes(&self) -> Vec<String> {
        if let Some(chosen) = &self.benchmark {
            return vec![chosen.clone()];
        }
        let has = |wanted| {
            let mut symbols = self.trades.iter().map(|t| &t.symbol);
            symbols.any(|s| self.region(s) == wanted)
        };
        let mut indexes = Vec::new();
        if has(Region::Korea) {
            indexes.push(KOREA_INDEX.to_owned());
        }
        if indexes.is_empty() || has(Region::Us) || has(Region::Other) {
            indexes.push(US_INDEX.to_owned());
        }
        indexes
    }

    /// The day to ask histories from.
    pub fn first_day(&self) -> NaiveDate {
        let trades = self.trades.iter().map(|t| t.date);
        let cash = self.cash.iter().map(|c| c.date);
        trades.chain(cash).min().unwrap_or(self.today)
    }

    fn requests(&self) -> (BTreeSet<String>, BTreeSet<String>) {
        let mut symbols: BTreeSet<String> = self.trades.iter().map(|t| t.symbol.clone()).collect();
        symbols.extend(self.indexes());
        let mut currencies: BTreeSet<String> =
            self.cash.iter().map(|c| c.currency.clone()).collect();
        currencies.extend(self.balance.iter().map(|b| b.1.clone()));
        (symbols, currencies)
    }

    /// Every history the report needs.
    pub fn market<E>(
        &self,
        fetch: impl FnMut(&str) -> Result<Option<Series>, E>,
    ) -> Result<Market, E> {
        let (symbols, currencies) = self.requests();
        gather(&symbols, &self.currency, &currencies, fetch)
    }

    /// Fetch independent symbols together; listing currencies determine the second, FX batch.
    pub fn market_batched<E>(
        &self,
        fetch: impl FnMut(&BTreeSet<String>) -> Result<Market, E>,
    ) -> Result<Market, E> {
        let (symbols, currencies) = self.requests();
        gather_charts(&symbols, &self.currency, &currencies, fetch)
    }
}

/// The same money in the index.
#[derive(Clone, Debug, Serialize)]
pub struct Versus {
    pub end_value: f64,
    pub gain: f64,
    pub rate: Option<f64>,
    /// The portfolio's gain less the index's.
    pub difference: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Period {
    pub label: String,
    pub from: String,
    pub to: String,
    pub days: i64,
    pub start_value: f64,
    pub put_in: f64,
    pub taken_out: f64,
    pub end_value: f64,
    pub gain: Option<f64>,
    /// A fraction: 0.1 is ten percent.
    pub rate: Option<f64>,
    /// `rate` is per year; otherwise it is over the period.
    pub yearly: bool,
    pub index: Option<Versus>,
    /// Why a number is absent.
    pub missing: Vec<String>,
    /// A value at the start or end comes from an old trade price, not from a close.
    pub estimate: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Report {
    pub currency: String,
    pub as_of: String,
    pub index_symbol: String,
    /// Why that one.
    pub index_why: Why,
    pub since_first_trade: Option<Period>,
    pub years: Vec<Period>,
    pub with_cash: Option<Period>,
    /// Why there is no number at all.
    pub missing: Vec<String>,
    pub notes: Vec<String>,
}

struct Book<'a> {
    currency: &'a str,
    market: &'a Market,
    rows: Vec<Trade>,
    /// Money put in is negative.
    flows: Vec<(NaiveDate, f64)>,
    index: String,
    boundary_estimates: RefCell<BTreeSet<String>>,
    /// Restores the chart's figures across spin-offs.
    restated: Restated,
}

impl Book<'_> {
    fn rate(&self, from: &str, date: NaiveDate) -> Result<f64, String> {
        let (major, part) = unit(from);
        if from == self.currency {
            return Ok(1.0);
        }
        if major == self.currency {
            return Ok(part);
        }
        let symbol = rate_symbol(from, self.currency);
        let series = self.market.get(&symbol);
        series
            .and_then(|s| on(&s.close, date))
            .map(|r| r * part)
            .ok_or_else(|| format!("no exchange rate {symbol} around {date}"))
    }

    fn symbol_rate(&self, symbol: &str, date: NaiveDate) -> Result<f64, String> {
        let currency = currency_of(symbol, self.market)
            .ok_or_else(|| format!("the currency of {symbol} is unknown: no Yahoo history"))?;
        self.rate(&currency, date)
    }

    fn held(&self, date: NaiveDate) -> BTreeMap<&str, f64> {
        let mut held = BTreeMap::new();
        for row in self.rows.iter().filter(|r| r.date <= date) {
            let signed = if row.buy { row.quantity } else { -row.quantity };
            *held.entry(row.symbol.as_str()).or_insert(0.0) += signed;
        }
        held.retain(|_, shares: &mut f64| *shares > SMALL);
        held
    }

    /// The holdings at the close of `date`, and whether a trade price stood in for a close.
    fn value(&self, date: NaiveDate) -> Result<(f64, bool), Vec<String>> {
        let (mut total, mut missing, mut estimate) = (0.0, Vec::new(), false);
        for (symbol, shares) in self.held(date) {
            let series = self.market.get(symbol);
            let price = series.and_then(|s| on(&s.close, date));
            let price = price.map(|close| close * self.restated.scale(symbol, date));
            let price = price.or_else(|| {
                // A missing listing history is different from a stale quote on an active chart.
                // Estimate only the year boundary, never a current valuation on another date.
                if date.month() != 12 || date.day() != 31 || series.is_some_and(|s| !s.close.is_empty()) {
                    return None;
                }
                let trade = self.rows.iter().filter(|row| row.symbol == symbol)
                    .filter(|row| (date - row.date).num_days().abs() <= 60)
                    .min_by_key(|row| ((date - row.date).num_days().abs(), row.date))?;
                let currency = currency_of(symbol, self.market)?;
                self.boundary_estimates.borrow_mut().insert(format!("{symbol}: {date} estimated from the {} trade at {} {currency} (Yahoo history and dividends unavailable).", trade.date, trade.price));
                estimate = true;
                Some(trade.price)
            });
            match (price, self.symbol_rate(symbol, date)) {
                (Some(price), Ok(rate)) => total += shares * price * rate,
                (None, _) => missing.push(format!("no price for {symbol} around {date}")),
                (_, Err(why)) => missing.push(why),
            }
        }
        if missing.is_empty() {
            Ok((total, estimate))
        } else {
            Err(missing)
        }
    }

    /// The index's price after dividends, in the portfolio's currency.
    fn index_price(&self, date: NaiveDate) -> Option<f64> {
        let series = self.market.get(&self.index)?;
        // The first days may be before the index's first close of this history.
        let price = on(&series.adjusted, date)?;
        Some(price * self.rate(&series.currency, date).ok()?)
    }

    fn versus(
        &self,
        period: &Period,
        start: NaiveDate,
        end: NaiveDate,
        flows: &[(NaiveDate, f64)],
    ) -> Option<Versus> {
        let mut units = if period.start_value > 0.0 {
            period.start_value / self.index_price(start)?
        } else {
            0.0
        };
        for (date, amount) in flows {
            units -= amount / self.index_price(*date)?;
        }
        let end_value = units * self.index_price(end)?;
        let net: f64 = flows.iter().map(|f| f.1).sum();
        let gain = end_value + net - period.start_value;
        let mut list = vec![(start, -period.start_value), (end, end_value)];
        list.extend_from_slice(flows);
        list.retain(|f| f.1 != 0.0);
        let rate = period_rate(&list, start, end).ok().map(|r| {
            if period.yearly {
                yearly(r, period.days)
            } else {
                r
            }
        });
        Some(Versus {
            end_value,
            gain,
            rate,
            difference: period.gain? - gain,
        })
    }

    /// `opening`: the shares held at the close of `start` open the period.
    fn period(
        &self,
        label: String,
        start: NaiveDate,
        opening: bool,
        end: NaiveDate,
        per_year: bool,
    ) -> Period {
        let days = (end - start).num_days();
        let mut period = Period {
            label,
            from: start.to_string(),
            to: end.to_string(),
            days,
            yearly: per_year && days >= 365,
            ..Period::default()
        };
        let flows: Vec<(NaiveDate, f64)> = self
            .flows
            .iter()
            .filter(|f| (f.0 > start || (!opening && f.0 == start)) && f.0 <= end)
            .copied()
            .collect();
        period.put_in = flows.iter().filter(|f| f.1 < 0.0).map(|f| -f.1).sum();
        period.taken_out = flows.iter().filter(|f| f.1 > 0.0).map(|f| f.1).sum();
        let start_value = if opening {
            self.value(start)
        } else {
            Ok((0.0, false))
        };
        match (start_value, self.value(end)) {
            (Ok(a), Ok(b)) => {
                (period.start_value, period.end_value) = (a.0, b.0);
                period.estimate = a.1 || b.1;
            }
            (a, b) => {
                period.missing.extend(a.err().into_iter().flatten());
                period.missing.extend(b.err().into_iter().flatten());
                return period;
            }
        }
        period.gain =
            Some(period.end_value + period.taken_out - period.put_in - period.start_value);
        let mut list = vec![(start, -period.start_value), (end, period.end_value)];
        list.extend_from_slice(&flows);
        list.retain(|f| f.1 != 0.0);
        match period_rate(&list, start, end) {
            Ok(r) => period.rate = Some(if period.yearly { yearly(r, days) } else { r }),
            Err(why) => period.missing.push(why.words().to_owned()),
        }
        period.index = self.versus(&period, start, end, &flows);
        if period.index.is_none() {
            period.missing.push(format!(
                "no {} history for this period, so no comparison",
                self.index
            ));
        }
        period
    }
}

/// The report, or the reasons it has no number.
pub fn report(input: &Input, market: &Market) -> Report {
    let mut report = Report {
        currency: input.currency.clone(),
        as_of: input.today.to_string(),
        index_symbol: input.indexes().swap_remove(0),
        index_why: Why::default(),
        since_first_trade: None,
        years: Vec::new(),
        with_cash: None,
        missing: input.unreadable.clone(),
        notes: Vec::new(),
    };
    let trades: Vec<Trade> = input
        .trades
        .iter()
        .filter(|t| t.date <= input.today)
        .cloned()
        .collect();
    let mut restated = restate(&trades, market);
    for (symbol, count) in &restated.counted {
        report.notes.push(format!(
            "{symbol}: rows from before a split, counted in today's shares: {count}"
        ));
    }
    report.notes.extend(kept_note(&restated.kept));
    let rows = std::mem::take(&mut restated.rows);
    let Some(first) = rows.first().map(|r| r.date) else {
        report.missing.push("no trades are recorded".into());
        return report;
    };
    report.missing.extend(oversold(&rows));
    let mut book = Book {
        currency: &input.currency,
        market,
        rows,
        flows: Vec::new(),
        index: String::new(),
        boundary_estimates: RefCell::default(),
        restated,
    };
    let mut flows = Vec::new();
    // Where the money put into stocks went, to choose the index.
    let (mut korea, mut us, mut stock) = (0.0, 0.0, 0.0);
    for row in &book.rows {
        match book.symbol_rate(&row.symbol, row.date) {
            Ok(rate) => {
                let shares = row.quantity * row.price;
                let amount = if row.buy {
                    -(shares + row.fee)
                } else {
                    shares - row.fee
                };
                flows.push((row.date, amount * rate));
                let region = input.region(&row.symbol);
                if row.buy && region != Region::NotStock {
                    let put = shares * rate;
                    stock += put;
                    korea += if region == Region::Korea { put } else { 0.0 };
                    us += if region == Region::Us { put } else { 0.0 };
                }
            }
            Err(why) => report.missing.push(why),
        }
    }
    let (index, why) = match (&input.benchmark, Region::majority(korea, us, stock)) {
        (Some(chosen), _) => (chosen.clone(), Why::Chosen),
        (None, Some(Region::Korea)) => (KOREA_INDEX.to_owned(), Why::Korea),
        (None, Some(Region::Us)) => (US_INDEX.to_owned(), Why::Us),
        (None, _) => (US_INDEX.to_owned(), Why::NoMajority),
    };
    book.index.clone_from(&index);
    (report.index_symbol, report.index_why) = (index, why);
    let symbols: BTreeSet<&str> = book.rows.iter().map(|r| r.symbol.as_str()).collect();
    let mut dividends = 0;
    let mut no_history = Vec::new();
    for symbol in symbols {
        let Some(series) = market.get(symbol) else {
            no_history.push(symbol.to_owned());
            continue;
        };
        for (date, per_share) in &series.dividends {
            if *date > input.today {
                continue;
            }
            let shares: f64 = book
                .rows
                .iter()
                .filter(|r| r.symbol == symbol && r.date < *date)
                .map(|r| if r.buy { r.quantity } else { -r.quantity })
                .sum();
            if shares <= SMALL {
                continue;
            }
            match book.symbol_rate(symbol, *date) {
                Ok(rate) => {
                    let per_share = per_share * book.restated.scale(symbol, *date);
                    flows.push((*date, shares * per_share * rate));
                    dividends += 1;
                }
                Err(why) => report.missing.push(why),
            }
        }
    }
    let mut income = 0;
    for entry in input.cash.iter().filter(|c| c.date <= input.today) {
        match entry.kind {
            CashKind::Fee => match book.rate(&entry.currency, entry.date) {
                // A fee before the first buy still counts, from that day.
                Ok(rate) => flows.push((entry.date.max(first), -entry.amount * rate)),
                Err(why) => report.missing.push(why),
            },
            CashKind::Income => income += 1,
            CashKind::Deposit | CashKind::Withdrawal => {}
        }
    }
    if dividends > 0 {
        report.notes.push(format!(
            "dividends counted before tax on their ex-date: {dividends}; tax counts if it is recorded as a fee"
        ));
    }
    if income > 0 {
        report.notes.push(format!(
            "{income} income entries are left out of the figures without idle cash"
        ));
    }
    if !report.missing.is_empty() {
        report.missing.dedup();
        return report;
    }
    flows.sort_by_key(|f| f.0);
    book.flows = flows;

    let today = input.today;
    for year in first.year()..=today.year() {
        if input.year.is_some_and(|only| only != year) {
            continue;
        }
        let (Some(before), Some(last)) = (
            NaiveDate::from_ymd_opt(year - 1, 12, 31),
            NaiveDate::from_ymd_opt(year, 12, 31),
        ) else {
            continue;
        };
        let opening = first <= before;
        let start = if opening { before } else { first };
        let end = last.min(today);
        if end < start
            || (book.held(start).is_empty()
                && !book.flows.iter().any(|f| f.0 > start && f.0 <= end))
        {
            continue;
        }
        report
            .years
            .push(book.period(year.to_string(), start, opening, end, false));
    }
    if let Some(year) = input.year {
        if report.years.is_empty() {
            report
                .missing
                .push(format!("nothing was held or traded in {year}"));
        }
    } else {
        report.since_first_trade =
            Some(book.period("since the first trade".into(), first, false, today, true));
        with_cash(input, &mut book, &mut report);
    }
    let boundary_estimates = book.boundary_estimates.into_inner();
    for symbol in no_history {
        if !boundary_estimates.iter().any(|line| {
            line.split_once(':')
                .is_some_and(|(ticker, _)| ticker == symbol)
        }) {
            report.notes.push(format!(
                "{symbol}: Yahoo has no history, so any dividends are left out"
            ));
        }
    }
    report.notes.extend(boundary_estimates);
    report
}

/// The figure that counts idle cash, when deposits are recorded and trades move the balance.
fn with_cash(input: &Input, book: &mut Book, report: &mut Report) {
    if input.cash.is_empty() {
        return;
    }
    let mut leave = |why: &str| {
        report
            .notes
            .push(format!("no figure with idle cash: {why}"));
    };
    let Some((balance, currency)) = &input.balance else {
        return leave("Yahoo shows no cash balance");
    };
    if !input.trades_move_cash {
        return leave("trades do not move the cash balance of this portfolio");
    }
    let mut outside = Vec::new();
    // Trades, dividends and fees are already in the flows; add the other cash rows and follow
    // the balance to see that the deposits explain the buys.
    let mut moves = book.flows.clone();
    for entry in input.cash.iter().filter(|c| c.date <= input.today) {
        let Ok(rate) = book.rate(&entry.currency, entry.date) else {
            return leave("an exchange rate is missing");
        };
        let amount = entry.amount * rate;
        match entry.kind {
            CashKind::Deposit => {
                outside.push((entry.date, -amount));
                moves.push((entry.date, amount));
            }
            CashKind::Withdrawal => {
                outside.push((entry.date, amount));
                moves.push((entry.date, -amount));
            }
            CashKind::Income => moves.push((entry.date, amount)),
            CashKind::Fee => {}
        }
    }
    let deposited: f64 = outside.iter().filter(|f| f.1 < 0.0).map(|f| -f.1).sum();
    if deposited == 0.0 {
        return leave("no deposit is recorded");
    }
    moves.sort_by_key(|m| m.0);
    let mut running = 0.0;
    for (i, (date, amount)) in moves.iter().enumerate() {
        running += amount;
        let day_ends = moves.get(i + 1).is_none_or(|next| next.0 != *date);
        if day_ends && running < -0.01 * deposited {
            return leave(&format!(
                "the recorded deposits do not cover the buys by {date}"
            ));
        }
    }
    let Ok(rate) = book.rate(currency, input.today) else {
        return leave("an exchange rate is missing");
    };
    let cash_now = balance * rate;
    let Some(start) = outside.iter().chain(&book.flows).map(|f| f.0).min() else {
        return;
    };
    let Ok((holdings, _)) = book.value(input.today) else {
        return leave("a price is missing");
    };
    let days = (input.today - start).num_days();
    let mut period = Period {
        label: "with idle cash".into(),
        from: start.to_string(),
        to: input.today.to_string(),
        days,
        put_in: deposited,
        taken_out: outside.iter().filter(|f| f.1 > 0.0).map(|f| f.1).sum(),
        end_value: holdings + cash_now,
        yearly: days >= 365,
        ..Period::default()
    };
    period.gain = Some(period.end_value + period.taken_out - period.put_in);
    let mut list = outside.clone();
    list.push((input.today, period.end_value));
    match period_rate(&list, start, input.today) {
        Ok(r) => period.rate = Some(if period.yearly { yearly(r, days) } else { r }),
        Err(why) => period.missing.push(why.words().to_owned()),
    }
    period.index = book.versus(&period, start, input.today, &outside);
    report.with_cash = Some(period);
}

/// An amount with thousands separators; won and yen without a fraction.
pub fn money(amount: f64, currency: &str) -> String {
    let places = if matches!(currency, "KRW" | "JPY") {
        0
    } else {
        2
    };
    let text = format!("{:.places$}", amount.abs());
    let (whole, part) = text.split_at(text.find('.').unwrap_or(text.len()));
    let mut grouped = String::new();
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let zero = text.bytes().all(|b| b == b'0' || b == b'.');
    let sign = if amount < 0.0 && !zero { "-" } else { "" };
    format!("{sign}{grouped}{part}")
}

impl Period {
    fn lines(&self, currency: &str, index: &str, out: &mut Vec<String>) {
        let estimate = if self.estimate {
            "  estimate: a value is taken from a trade price"
        } else {
            ""
        };
        out.push(format!(
            "{}  ({} to {}, {} days){estimate}",
            self.label, self.from, self.to, self.days
        ));
        let span = if self.yearly {
            " a year"
        } else {
            " over the period"
        };
        let rate = |r: Option<f64>| {
            r.map_or_else(
                || "no rate".to_owned(),
                // Adding zero drops the sign of a rounded-off nothing.
                |r| format!("{:.2}%{span}", (r * 1e4).round() / 100.0 + 0.0),
            )
        };
        if let Some(gain) = self.gain {
            let estimate = if self.estimate { "  (estimate)" } else { "" };
            out.push(format!(
                "  gain {} {currency}  return {}{estimate}",
                money(gain, currency),
                rate(self.rate)
            ));
            out.push(format!(
                "  value at start {}  put in {}  taken out {}  value at end {}",
                money(self.start_value, currency),
                money(self.put_in, currency),
                money(self.taken_out, currency),
                money(self.end_value, currency)
            ));
        }
        if let Some(v) = &self.index {
            let side = if v.difference >= 0.0 {
                "ahead"
            } else {
                "behind"
            };
            // Taking out more than the index grew to leaves it owing: no rate then.
            let return_ = if v.end_value < -0.005 {
                "(it could not have paid all you took out)".to_owned()
            } else {
                format!("return {}", rate(v.rate))
            };
            out.push(format!(
                "  same money in {index}: gain {}  {return_}  you are {side} by {}",
                money(v.gain, currency),
                money(v.difference.abs(), currency)
            ));
        }
        for why in &self.missing {
            out.push(format!("  missing: {why}"));
        }
    }
}

impl Report {
    /// The report for people.
    pub fn lines(&self) -> Vec<String> {
        let index = match self.index_symbol.as_str() {
            KOREA_INDEX => "KODEX 200 (069500.KS, adjusted closes)".to_owned(),
            US_INDEX => "the S&P 500 with dividends (SPY)".to_owned(),
            index if index.starts_with('^') => {
                format!("{index} (a price index, without dividends)")
            }
            other => format!("{other} (adjusted closes)"),
        };
        let mut out = vec![format!(
            "Returns in {} as of {}, money-weighted, from the recorded trades",
            self.currency, self.as_of
        )];
        for why in &self.missing {
            out.push(format!("No number. Missing: {why}"));
        }
        if self.since_first_trade.is_some() || !self.years.is_empty() {
            let converted = if self.index_symbol == US_INDEX && self.currency != "USD" {
                let rate = rate_symbol("USD", &self.currency);
                format!(", in {} at each day's {rate}", self.currency)
            } else {
                String::new()
            };
            out.push(format!(
                "Compared with {index}{converted}: {}. --benchmark chooses another.",
                self.index_why.words()
            ));
        }
        if let Some(period) = &self.since_first_trade {
            period.lines(&self.currency, &index, &mut out);
        }
        for period in &self.years {
            period.lines(&self.currency, &index, &mut out);
        }
        if let Some(period) = &self.with_cash {
            period.lines(&self.currency, &index, &mut out);
        }
        for note in &self.notes {
            out.push(format!("note: {note}"));
        }
        out
    }
}
