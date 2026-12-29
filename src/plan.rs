//! What a trade file asks for, and what of it a portfolio still lacks.
use crate::{AdditionWarning, Notes, Result, dividends::Dividend, settings};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Trade {
    #[serde(rename = "type")]
    pub kind: String,
    pub symbol: String,
    /// YYYYMMDD
    pub date: String,
    pub quantity: f64,
    pub price: f64,
    pub commission: Option<f64>,
    #[serde(default)]
    pub note: String,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Cash {
    #[serde(rename = "type")]
    pub kind: String,
    pub date: String,
    pub amount: f64,
    pub currency: String,
    #[serde(default)]
    pub note: String,
}

/// The content of a trade file.
#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Orders {
    pub portfolio: String,
    #[serde(default)]
    pub trades: Vec<Trade>,
    #[serde(default)]
    pub cash: Vec<Cash>,
    /// Shares per symbol that the broker shows after these entries.
    #[serde(default)]
    pub expect: BTreeMap<String, f64>,
}

type TradeKey = (String, String, String, Decimal, Decimal);
type CashKey = (String, String, Decimal, String);

impl Trade {
    // Without intraday timestamps, submit buys before sales on the same day.
    pub(crate) fn send_order(&self) -> (&str, &str) {
        (&self.date, &self.kind)
    }

    fn key(&self) -> Option<TradeKey> {
        Some((
            self.symbol.clone(),
            self.kind.clone(),
            self.date.clone(),
            settings::decimal_number(self.quantity).ok()?,
            settings::decimal_number(self.price).ok()?,
        ))
    }

    pub fn body(&self, portfolio: &str, position: &str) -> Value {
        let mut t = json!({"pfId": portfolio, "positionId": position, "type": self.kind, "date": self.date,
            "quantity": self.quantity, "pricePerShare": self.price, "comment": self.note});
        if let Some(fee) = self.commission {
            t["commission"] = json!(fee);
        }
        json!({ "transaction": t })
    }
}

impl Cash {
    pub fn body(&self, portfolio: &str) -> Value {
        json!({"transaction": {"pfId": portfolio, "date": self.date, "type": self.kind,
            "quantity": self.amount, "comment": self.note, "currency": self.currency}})
    }
}

/// The row with the given fields replaced, checked like a new entry.
pub fn edited(row: &Value, fields: &[(&str, Option<Value>)]) -> Result<Value> {
    let mut new = row.clone();
    for (name, value) in fields {
        if let Some(v) = value {
            new[*name] = v.clone();
        }
    }
    let number = |n: &str| new[n].as_f64().unwrap_or(0.0);
    let cash = new["positionId"].as_str().is_none_or(|p| p == "cash");
    if cash && (!new["pricePerShare"].is_null() || !new["commission"].is_null()) {
        return Err("a cash entry has no price or commission".into());
    }
    let orders = Orders {
        portfolio: String::new(),
        trades: if cash {
            vec![]
        } else {
            vec![Trade {
                kind: text(&new, "type"),
                symbol: text(&new, "symbol"),
                date: text(&new, "date"),
                quantity: number("quantity"),
                price: number("pricePerShare"),
                commission: new["commission"].as_f64(),
                note: String::new(),
            }]
        },
        cash: if cash {
            vec![Cash {
                kind: text(&new, "type"),
                date: text(&new, "date"),
                amount: number("quantity"),
                currency: text(&new, "currency"),
                note: String::new(),
            }]
        } else {
            vec![]
        },
        expect: BTreeMap::new(),
    };
    check(&orders)?;
    Ok(new)
}

pub fn edit_body(portfolio: &str, row: &Value) -> Value {
    let cash = row["positionId"].as_str().is_none_or(|p| p == "cash");
    let names: &[&str] = if cash {
        &["id", "date", "type", "quantity", "comment", "currency"]
    } else {
        &[
            "id",
            "positionId",
            "type",
            "date",
            "quantity",
            "pricePerShare",
            "commission",
            "comment",
        ]
    };
    let mut body = json!({ "pfId": portfolio });
    for name in names {
        if !row[*name].is_null() {
            body[*name] = row[*name].clone();
        }
    }
    json!({ "transaction": body })
}

/// The list with the given entries first and the others after them, unchanged.
pub fn first(all: &[String], given: &[String]) -> Result<Vec<String>> {
    for (n, g) in given.iter().enumerate() {
        if !all.contains(g) || given[..n].contains(g) {
            return Err(format!("{g} is not in the list or was given twice").into());
        }
    }
    let rest = all.iter().filter(|a| !given.contains(a));
    Ok(given.iter().chain(rest).cloned().collect())
}

/// A real calendar day in compact YYYYMMDD form, from 2000 through 2099.
pub fn day(text: &str) -> bool {
    text.len() == 8
        && text.starts_with("20")
        && text.bytes().all(|b| b.is_ascii_digit())
        && chrono::NaiveDate::parse_from_str(text, "%Y%m%d").is_ok()
}

pub fn check(orders: &Orders) -> Result<()> {
    for t in &orders.trades {
        let fee = t
            .commission
            .is_none_or(|c| c >= 0.0 && settings::decimal_number(c).is_ok());
        let sums = t.quantity > 0.0 && t.price > 0.0 && t.key().is_some();
        if !matches!(t.kind.as_str(), "BUY" | "SELL")
            || !day(&t.date)
            || !sums
            || !fee
            || t.symbol.is_empty()
        {
            return Err(format!("bad trade: {t:?}").into());
        }
    }
    for c in &orders.cash {
        let kind = matches!(c.kind.as_str(), "DEPOSIT" | "WITHDRAWAL" | "FEE" | "INCOME");
        if !kind
            || !day(&c.date)
            || settings::decimal_number(c.amount).is_err()
            || c.amount <= 0.0
            || c.currency.len() != 3
        {
            return Err(format!("bad cash entry: {c:?}").into());
        }
    }
    Ok(())
}

fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or("").to_owned()
}

/// Multiplicity matters. Reserve exact matches for the whole input before using a
/// fee/note mismatch to stand for an already recorded fill.
fn missing_rows<T: Clone, K: Eq + std::hash::Hash>(
    wanted: &[T],
    mut have: HashMap<K, Vec<&Value>>,
    key: impl Fn(&T) -> Option<K>,
    matches: impl Fn(&T, &Value) -> bool,
    warning: impl Fn(&T, &Value) -> AdditionWarning,
    mut again: impl FnMut(&Value) -> Result<bool>,
) -> Result<(Vec<T>, Vec<AdditionWarning>)> {
    let mut matched = Vec::with_capacity(wanted.len());
    for row in wanted {
        let exact = key(row).and_then(|k| {
            let candidates = have.get_mut(&k)?;
            let n = candidates.iter().position(|old| matches(row, old))?;
            Some(candidates.remove(n))
        });
        matched.push(exact);
    }
    let mut missing = Vec::new();
    let mut warnings = Vec::new();
    for (row, exact) in wanted.iter().zip(matched) {
        let old = exact.or_else(|| key(row).and_then(|k| have.get_mut(&k)?.pop()));
        if let Some(old) = old
            && !again(old)?
        {
            if exact.is_none() {
                warnings.push(warning(row, old));
            }
        } else {
            missing.push(row.clone());
        }
    }
    Ok((missing, warnings))
}

pub(crate) fn missing(
    wanted: &[Trade],
    present: &[Value],
    again: impl FnMut(&Value) -> Result<bool>,
) -> Result<(Vec<Trade>, Vec<AdditionWarning>)> {
    let mut have: HashMap<TradeKey, Vec<&Value>> = HashMap::new();
    for p in present {
        if let (Ok(quantity), Ok(price)) = (
            settings::decimal(&p["quantity"]),
            settings::decimal(&p["pricePerShare"]),
        ) {
            let key = (
                text(p, "symbol"),
                text(p, "type"),
                text(p, "date"),
                quantity,
                price,
            );
            have.entry(key).or_default().push(p);
        }
    }
    let fee = |t: &Trade| t.commission.and_then(|n| settings::decimal_number(n).ok());
    missing_rows(
        wanted,
        have,
        Trade::key,
        |t, p| {
            (t.commission.is_none() || settings::decimal(&p["commission"]).ok() == fee(t))
                && text(p, "comment") == t.note
        },
        |t, p| AdditionWarning::AlreadyThereDiffers {
            symbol: t.symbol.clone(),
            date: t.date.clone(),
            fee_yahoo: settings::decimal(&p["commission"]).ok(),
            fee_input: fee(t),
            note_yahoo: text(p, "comment"),
            note_input: t.note.clone(),
        },
        again,
    )
}

pub(crate) fn missing_cash(
    wanted: &[Cash],
    present: &[Value],
    again: impl FnMut(&Value) -> Result<bool>,
) -> Result<(Vec<Cash>, Vec<AdditionWarning>)> {
    let mut have: HashMap<CashKey, Vec<&Value>> = HashMap::new();
    for p in present {
        if let Ok(amount) = settings::decimal(&p["quantity"]) {
            have.entry((
                text(p, "type"),
                text(p, "date"),
                amount.abs(),
                text(p, "currency"),
            ))
            .or_default()
            .push(p);
        }
    }
    missing_rows(
        wanted,
        have,
        |c| {
            Some((
                c.kind.clone(),
                c.date.clone(),
                settings::decimal_number(c.amount).ok()?,
                c.currency.clone(),
            ))
        },
        |c, p| text(p, "comment") == c.note,
        |c, p| AdditionWarning::AlreadyThereDiffers {
            symbol: format!("{} {}", c.currency, c.kind),
            date: c.date.clone(),
            fee_yahoo: None,
            fee_input: None,
            note_yahoo: text(p, "comment"),
            note_input: c.note.clone(),
        },
        again,
    )
}

pub(crate) fn oversold(wanted: &[Trade], present: &[Value]) -> Result<Vec<AdditionWarning>> {
    let symbols: BTreeSet<_> = wanted
        .iter()
        .filter(|t| t.kind == "SELL")
        .map(|t| t.symbol.as_str())
        .collect();
    let mut timeline = Vec::new();
    for p in present {
        if let (Some(symbol), Some(date), Some(kind @ ("BUY" | "SELL"))) =
            (p["symbol"].as_str(), p["date"].as_str(), p["type"].as_str())
            && symbols.contains(symbol)
        {
            timeline.push((
                date,
                kind,
                false,
                symbol,
                settings::decimal(&p["quantity"])?,
            ));
        }
    }
    for row in wanted
        .iter()
        .filter(|t| symbols.contains(t.symbol.as_str()))
    {
        timeline.push((
            row.date.as_str(),
            row.kind.as_str(),
            true,
            row.symbol.as_str(),
            settings::decimal_number(row.quantity)?,
        ));
    }
    timeline.sort_by_key(|&(date, kind, planned, _, _)| (date, kind, planned));
    let mut amounts = HashMap::<_, Decimal>::new();
    let mut warnings = Vec::new();
    for (date, kind, planned, symbol, quantity) in timeline {
        let held = amounts.entry(symbol).or_default();
        let delta = if kind == "SELL" {
            if planned && quantity > *held {
                warnings.push(AdditionWarning::Oversold {
                    symbol: symbol.to_owned(),
                    date: date.to_owned(),
                    held: *held,
                    sold: quantity,
                });
            }
            -quantity
        } else {
            quantity
        };
        *held = held
            .checked_add(delta)
            .ok_or("share count is outside decimal range")?;
    }
    Ok(warnings)
}

pub fn shares(present: &[Value], symbol: &str) -> f64 {
    present
        .iter()
        .filter(|p| p["symbol"] == symbol)
        .map(|p| {
            p["quantity"].as_f64().unwrap_or(0.0) * if p["type"] == "SELL" { -1.0 } else { 1.0 }
        })
        .fold(0.0, std::ops::Add::add)
}

pub fn shares_decimal(present: &[Value], symbol: &str) -> Result<Decimal> {
    let mut total = Decimal::ZERO;
    for p in present {
        if p["symbol"] != symbol {
            continue;
        }
        let qty = settings::decimal(&p["quantity"])?;
        let delta = if p["type"] == "SELL" { -qty } else { qty };
        total = total
            .checked_add(delta)
            .ok_or("share count is outside decimal range")?;
    }
    Ok(total)
}

pub fn round_money(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

fn dec_to_f64(value: Decimal) -> Result<f64> {
    Ok(value.to_string().parse()?)
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct UnpaidDividend {
    pub symbol: String,
    /// YYYYMMDD
    pub ex_date: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
struct BrokerRaw {
    cash: Value,
    #[serde(default)]
    shares: HashMap<String, Value>,
    #[serde(default)]
    unpaid: Vec<UnpaidDividend>,
}

/// What the broker shows: cash, shares and dividends not yet paid.
#[derive(Clone, Debug, PartialEq)]
pub struct Broker {
    pub cash: Decimal,
    pub shares: BTreeMap<String, Decimal>,
    pub unpaid: Vec<UnpaidDividend>,
}

impl Broker {
    /// Reads a broker snapshot file.
    pub fn parse(json_text: &str) -> Result<Self> {
        parse_broker(json_text)
    }
}

fn parse_broker(json_text: &str) -> Result<Broker> {
    let raw: BrokerRaw = serde_json::from_str(json_text)?;
    let cash = settings::decimal(&raw.cash)?;
    let mut shares = BTreeMap::new();
    for (symbol, value) in raw.shares {
        if symbol.is_empty() {
            return Err("broker snapshot has an empty symbol".into());
        }
        shares.insert(symbol, settings::decimal(&value)?);
    }
    for u in &raw.unpaid {
        if u.symbol.is_empty() || !day(&u.ex_date) {
            return Err(format!("bad unpaid dividend entry: {u:?}").into());
        }
    }
    Ok(Broker {
        cash,
        shares,
        unpaid: raw.unpaid,
    })
}

pub fn tax_note(template: &str, symbol: &str, ex_date: &str) -> String {
    template
        .replace("{symbol}", symbol)
        .replace("{ex_date}", ex_date)
}

/// A tax counts as entered only under the configured text.
pub fn has_tax_entry(cash_rows: &[Value], template: &str, symbol: &str, ex_date: &str) -> bool {
    let expected = tax_note(template, symbol, ex_date);
    cash_rows.iter().any(|row| {
        row["type"] == "FEE"
            && row["date"].as_str() == Some(ex_date)
            && row["comment"].as_str() == Some(expected.as_str())
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct TaxedDividend {
    pub dividend: Dividend,
    #[serde(serialize_with = "number")]
    pub tax: Decimal,
    pub already_entered: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UnpaidCheck {
    pub symbol: String,
    pub ex_date: String,
    #[serde(serialize_with = "number")]
    pub gross: Decimal,
    #[serde(serialize_with = "number")]
    pub tax: Decimal,
    #[serde(serialize_with = "number")]
    pub net: Decimal,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShareDiff {
    pub symbol: String,
    #[serde(serialize_with = "number")]
    pub yahoo: Decimal,
    #[serde(serialize_with = "number")]
    pub broker: Decimal,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ShareCount {
    pub symbol: String,
    #[serde(serialize_with = "number")]
    pub shares: Decimal,
}

/// Writes a decimal as a JSON number.
pub(crate) fn number<S: serde::Serializer>(
    value: &Decimal,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    let text = value.normalize().to_string();
    match text.parse::<i64>() {
        Ok(whole) => s.serialize_i64(whole),
        Err(_) => s.serialize_f64(text.parse().map_err(serde::ser::Error::custom)?),
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct CheckReport {
    pub share_diffs: Vec<ShareDiff>,
    /// Held in Yahoo but absent from the broker file: not known, so not a difference.
    pub unlisted: Vec<ShareCount>,
    pub dividends_since: Vec<TaxedDividend>,
    pub missing_taxes: Vec<TaxedDividend>,
    #[serde(serialize_with = "number")]
    pub missing_tax_total: Decimal,
    pub tax_entries: Vec<Cash>,
    pub unpaid: Vec<UnpaidCheck>,
    pub unpaid_warnings: Vec<String>,
    #[serde(serialize_with = "number")]
    pub unpaid_gross_total: Decimal,
    #[serde(serialize_with = "number")]
    pub unpaid_tax_total: Decimal,
    #[serde(serialize_with = "number")]
    pub unpaid_net_total: Decimal,
    #[serde(serialize_with = "number")]
    pub yahoo_cash: Decimal,
    #[serde(serialize_with = "number")]
    pub broker_cash: Decimal,
    #[serde(serialize_with = "number")]
    pub remainder: Decimal,
    pub adjust_entry: Option<Cash>,
}

#[allow(clippy::too_many_arguments)]
pub fn check_portfolio(
    notes: &Notes,
    yahoo_cash: Decimal,
    broker: &Broker,
    trades: &[Value],
    cash_rows: &[Value],
    dividends: &[Dividend],
    tax_rate: Decimal,
    tax_since: &str,
    currency: &str,
    today: &str,
    failed_symbols: &BTreeSet<String>,
) -> Result<CheckReport> {
    let mut symbols: BTreeSet<String> = broker.shares.keys().cloned().collect();
    for t in trades {
        if let Some(s) = t["symbol"].as_str() {
            symbols.insert(s.to_owned());
        }
    }
    let mut share_diffs = Vec::new();
    let mut unlisted = Vec::new();
    for symbol in symbols {
        let yahoo_qty = shares_decimal(trades, &symbol)?;
        match broker.shares.get(&symbol) {
            Some(&qty) if qty != yahoo_qty => share_diffs.push(ShareDiff {
                symbol,
                yahoo: yahoo_qty,
                broker: qty,
            }),
            None if !yahoo_qty.is_zero() => unlisted.push(ShareCount {
                symbol,
                shares: yahoo_qty,
            }),
            _ => {}
        }
    }

    let mut dividends_since = Vec::new();
    let mut missing_taxes = Vec::new();
    let mut missing_tax_total = Decimal::ZERO;
    let mut tax_entries = Vec::new();
    for d in dividends {
        if d.ex_date.as_str() < tax_since {
            continue;
        }
        let tax = round_money(d.gross * tax_rate);
        let already_entered = has_tax_entry(cash_rows, &notes.dividend_tax, &d.symbol, &d.ex_date);
        let item = TaxedDividend {
            dividend: d.clone(),
            tax,
            already_entered,
        };
        if !already_entered && tax > Decimal::ZERO {
            missing_tax_total += tax;
            tax_entries.push(Cash {
                kind: "FEE".into(),
                date: d.ex_date.clone(),
                amount: dec_to_f64(tax)?,
                currency: currency.to_owned(),
                note: tax_note(&notes.dividend_tax, &d.symbol, &d.ex_date),
            });
            missing_taxes.push(item.clone());
        }
        dividends_since.push(item);
    }

    let mut unpaid = Vec::new();
    let mut unpaid_warnings = Vec::new();
    let mut unpaid_gross_total = Decimal::ZERO;
    let mut unpaid_tax_total = Decimal::ZERO;
    let mut unpaid_net_total = Decimal::ZERO;
    for u in &broker.unpaid {
        if failed_symbols.contains(&u.symbol) {
            unpaid_warnings.push(format!(
                "unpaid dividend {} {} could not be verified (symbol unreadable)",
                u.symbol, u.ex_date
            ));
            continue;
        }
        let matched: Vec<&Dividend> = dividends
            .iter()
            .filter(|d| d.symbol == u.symbol && d.ex_date == u.ex_date)
            .collect();
        if matched.is_empty() {
            unpaid_warnings.push(format!(
                "unpaid dividend {} {} not found in chart dividends",
                u.symbol, u.ex_date
            ));
            continue;
        }
        let gross: Decimal = matched.iter().map(|d| d.gross).sum();
        let tax: Decimal = matched
            .iter()
            .map(|d| round_money(d.gross * tax_rate))
            .sum();
        let net = gross - tax;
        unpaid_gross_total += gross;
        unpaid_tax_total += tax;
        unpaid_net_total += net;
        unpaid.push(UnpaidCheck {
            symbol: u.symbol.clone(),
            ex_date: u.ex_date.clone(),
            gross,
            tax,
            net,
        });
    }

    let remainder = yahoo_cash - missing_tax_total - unpaid_net_total - broker.cash;
    let rounded_rem = round_money(remainder);
    let adjust_entry = if rounded_rem > Decimal::ZERO {
        Some(Cash {
            kind: "FEE".into(),
            date: today.to_owned(),
            amount: dec_to_f64(rounded_rem)?,
            currency: currency.to_owned(),
            note: notes.cash_correction.clone(),
        })
    } else if rounded_rem < Decimal::ZERO {
        Some(Cash {
            kind: "INCOME".into(),
            date: today.to_owned(),
            amount: dec_to_f64(-rounded_rem)?,
            currency: currency.to_owned(),
            note: notes.cash_correction.clone(),
        })
    } else {
        None
    };

    Ok(CheckReport {
        share_diffs,
        unlisted,
        dividends_since,
        missing_taxes,
        missing_tax_total,
        tax_entries,
        unpaid,
        unpaid_warnings,
        unpaid_gross_total,
        unpaid_tax_total,
        unpaid_net_total,
        yahoo_cash,
        broker_cash: broker.cash,
        remainder,
        adjust_entry,
    })
}

/// Computes end-of-day cumulative cash balances ordered chronologically by YYYYMMDD.
pub fn dated_cash_series(
    trades: &[Value],
    cash_rows: &[Value],
    dividends: &[Dividend],
) -> Result<Vec<(String, Decimal)>> {
    let mut by_date: BTreeMap<String, Decimal> = BTreeMap::new();
    for t in trades {
        let date = text(t, "date");
        if !day(&date) {
            continue;
        }
        let qty = settings::decimal(&t["quantity"])?;
        let price = settings::decimal(&t["pricePerShare"])?;
        let comm = if t["commission"].is_null() {
            Decimal::ZERO
        } else {
            settings::decimal(&t["commission"])?
        };
        let delta = if t["type"] == "SELL" {
            qty * price - comm
        } else {
            -(qty * price) - comm
        };
        *by_date.entry(date).or_default() += delta;
    }
    for c in cash_rows {
        let date = text(c, "date");
        if !day(&date) {
            continue;
        }
        let amount = settings::decimal(&c["quantity"])?.abs();
        let delta = match c["type"].as_str().unwrap_or("") {
            "DEPOSIT" | "INCOME" => amount,
            "WITHDRAWAL" | "FEE" => -amount,
            _ => Decimal::ZERO,
        };
        *by_date.entry(date).or_default() += delta;
    }
    for d in dividends {
        if !day(&d.ex_date) {
            continue;
        }
        *by_date.entry(d.ex_date.clone()).or_default() += d.gross;
    }
    let mut running = Decimal::ZERO;
    let mut out = Vec::with_capacity(by_date.len());
    for (date, delta) in by_date {
        running += delta;
        out.push((date, running));
    }
    Ok(out)
}

/// Returns all `(date, balance)` pairs on or after `entry_date` where cash falls below zero.
pub fn negative_dates_from(
    series: &[(String, Decimal)],
    entry_date: &str,
) -> Vec<(String, Decimal)> {
    series
        .iter()
        .filter(|(d, bal)| d.as_str() >= entry_date && *bal < Decimal::ZERO)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trade(kind: &str, quantity: f64, price: f64) -> Trade {
        Trade {
            kind: kind.into(),
            symbol: "FERN".into(),
            date: "20261207".into(),
            quantity,
            price,
            commission: None,
            note: String::new(),
        }
    }

    fn row(kind: &str, quantity: f64, price: f64) -> Value {
        json!({"symbol": "FERN", "type": kind, "date": "20261207", "quantity": quantity, "pricePerShare": price})
    }

    fn missing(wanted: &[Trade], present: &[Value]) -> (Vec<Trade>, Vec<AdditionWarning>) {
        super::missing(wanted, present, |_| Ok(false)).unwrap()
    }

    #[test]
    fn equal_fills_are_counted() {
        let wanted = [trade("BUY", 1.0, 8.125), trade("BUY", 1.0, 8.125)];
        assert_eq!(missing(&wanted, &[]).0.len(), 2);
        assert_eq!(missing(&wanted, &[row("BUY", 1.0, 8.125)]).0.len(), 1);
        assert_eq!(
            missing(&wanted, &[row("BUY", 1.0, 8.125), row("BUY", 1.0, 8.125)])
                .0
                .len(),
            0
        );
    }

    #[test]
    fn tiny_distinct_crypto_fills_are_not_duplicates() {
        let wanted = [trade("BUY", 0.000_000_02, 9.25)];
        assert_eq!(
            missing(&wanted, &[row("BUY", 0.000_000_01, 9.25)]).0.len(),
            1
        );
        assert!(
            missing(&wanted, &[row("BUY", 0.000_000_02, 9.25)])
                .0
                .is_empty()
        );
        let wanted = [trade("BUY", 2.0, 8.125)];
        assert_eq!(
            missing(&wanted, &[row("BUY", 2.0, 8.125_000_000_000_002)])
                .0
                .len(),
            1
        );
    }

    #[test]
    fn a_sale_is_not_a_buy_and_missing_rows_keep_input_order() {
        let wanted = [trade("SELL", 1.0, 50.0), trade("BUY", 1.0, 50.0)];
        let left = missing(&wanted, &[]).0;
        assert_eq!(
            (left[0].kind.as_str(), left[1].kind.as_str()),
            ("SELL", "BUY")
        );
        assert_eq!(missing(&wanted, &[row("BUY", 1.0, 50.0)]).0[0].kind, "SELL");
        assert_eq!(
            shares(&[row("BUY", 5.0, 1.0), row("SELL", 2.0, 1.0)], "FERN"),
            3.0
        );
    }

    #[test]
    fn bad_entries_are_refused() {
        for bad in [
            trade("HOLD", 1.0, 1.0),
            trade("BUY", 0.0, 1.0),
            trade("BUY", 1.0, f64::NAN),
        ] {
            let orders = Orders {
                portfolio: "p_41".into(),
                trades: vec![bad],
                cash: vec![],
                expect: BTreeMap::new(),
            };
            assert!(check(&orders).is_err());
        }
    }

    #[test]
    fn given_entries_go_first() -> Result<()> {
        let list = |t: &str| t.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(first(&list("A B C D"), &list("C A"))?, list("C A B D"));
        assert!(first(&list("A B"), &list("X")).is_err());
        assert!(first(&list("A B"), &list("A A")).is_err());
        Ok(())
    }

    #[test]
    fn an_edit_keeps_the_other_fields() -> Result<()> {
        let mut old = row("BUY", 10.0, 12.625);
        old["id"] = json!("t1");
        old["positionId"] = json!("pos_41");
        let new = edited(
            &old,
            &[("pricePerShare", Some(json!(9.625))), ("comment", None)],
        )?;
        let body = &edit_body("p_41", &new)["transaction"];
        assert_eq!(body["pricePerShare"], 9.625);
        assert_eq!(
            (&body["quantity"], &body["id"]),
            (&json!(10.0), &json!("t1"))
        );
        assert!(edited(&old, &[("quantity", Some(json!(0.0)))]).is_err());
        let cash = json!({"positionId": "cash", "type": "FEE", "date": "20261223", "quantity": 1.0, "currency": "USD"});
        assert!(edited(&cash, &[("pricePerShare", Some(json!(1.0)))]).is_err());
        Ok(())
    }

    #[test]
    fn check_tax_once_and_remainder_formula() -> Result<()> {
        use std::str::FromStr;
        let dec = |s: &str| Decimal::from_str(s).unwrap();
        // The texts of one user's config.json.
        let sample = Notes {
            dividend_tax: "원천징수 {symbol} {ex_date}".into(),
            cash_correction: "잔액 조정".into(),
        };
        let broker = parse_broker(
            r#"{"cash": 43.24, "shares": {"FERN": 25}, "unpaid": [{"symbol": "FERN", "ex_date": "20261223"}]}"#,
        )?;
        let trades =
            vec![json!({"symbol": "FERN", "type": "BUY", "date": "20261201", "quantity": 25})];
        let divs = vec![Dividend {
            ex_date: "20261223".into(),
            symbol: "FERN".into(),
            shares: dec("25"),
            per_share: dec("0.24"),
            gross: dec("6.00"),
        }];
        let failed = BTreeSet::new();

        // First run: tax is missing, remainder = 62.75 - 0.90 - 5.10 - 43.24 = 13.51
        let first = check_portfolio(
            &sample,
            dec("62.75"),
            &broker,
            &trades,
            &[],
            &divs,
            dec("0.15"),
            "20261223",
            "USD",
            "20261229",
            &failed,
        )?;
        assert!(first.share_diffs.is_empty());

        // A symbol the broker file leaves out is named, not taken as sold.
        let two = [
            trades[0].clone(),
            json!({"symbol": "SPRUCE", "type": "BUY", "date": "20261201", "quantity": 3}),
        ];
        let partial = check_portfolio(
            &sample,
            dec("62.75"),
            &broker,
            &two,
            &[],
            &divs,
            dec("0.15"),
            "20261223",
            "USD",
            "20261229",
            &failed,
        )?;
        assert!(partial.share_diffs.is_empty());
        assert_eq!(
            partial.unlisted,
            [ShareCount {
                symbol: "SPRUCE".to_owned(),
                shares: dec("3")
            }]
        );
        assert_eq!(first.missing_taxes.len(), 1);
        assert_eq!(first.missing_tax_total, dec("0.90"));
        assert_eq!(first.unpaid_net_total, dec("5.10"));
        assert_eq!(first.remainder, dec("13.51"));
        let adj = first.adjust_entry.as_ref().unwrap();
        assert_eq!(
            (adj.kind.as_str(), adj.amount, adj.note.as_str()),
            ("FEE", 13.51, "잔액 조정")
        );

        // Second run: after tax FEE is entered, Yahoo cash drops by 0.90 and tax is skipped.
        let entered = vec![json!({
            "type": "FEE",
            "date": "20261223",
            "quantity": 0.90,
            "currency": "USD",
            "comment": tax_note(&sample.dividend_tax, "FERN", "20261223")
        })];
        // Under other note texts the same row is not the tax.
        assert!(!has_tax_entry(
            &entered,
            &Notes::default().dividend_tax,
            "FERN",
            "20261223"
        ));
        assert_eq!(
            tax_note(&Notes::default().dividend_tax, "FERN", "20261223"),
            "Dividend tax FERN 20261223"
        );
        let second = check_portfolio(
            &sample,
            dec("61.85"),
            &broker,
            &trades,
            &entered,
            &divs,
            dec("0.15"),
            "20261223",
            "USD",
            "20261229",
            &failed,
        )?;
        assert!(second.missing_taxes.is_empty());
        assert_eq!(second.missing_tax_total, dec("0"));
        assert!(second.tax_entries.is_empty());
        assert_eq!(second.remainder, dec("13.51"));

        // Earlier ex-date than dividend_tax_since: tax already entered in Yahoo, unpaid net still subtracted.
        let prior = check_portfolio(
            &sample,
            dec("72.02"),
            &parse_broker(
                r#"{"cash": 49.31, "shares": {"FERN": 25}, "unpaid": [{"symbol": "FERN", "ex_date": "20261223"}]}"#,
            )?,
            &trades,
            &[],
            &[Dividend {
                ex_date: "20261223".into(),
                symbol: "FERN".into(),
                shares: dec("25"),
                per_share: dec("0.432"),
                gross: dec("10.80"),
            }],
            dec("0.15"),
            "20261224",
            "USD",
            "20261229",
            &failed,
        )?;
        assert!(prior.missing_taxes.is_empty());
        assert_eq!(prior.unpaid_net_total, dec("9.18"));
        assert_eq!(prior.remainder, dec("13.53"));

        // Negative remainder produces INCOME adjustment.
        let neg = check_portfolio(
            &sample,
            dec("50.00"),
            &parse_broker(r#"{"cash": 60.00}"#)?,
            &trades,
            &[],
            &[],
            dec("0.15"),
            "20261224",
            "USD",
            "20261229",
            &failed,
        )?;
        let neg_adj = neg.adjust_entry.as_ref().unwrap();
        assert_eq!(
            (neg_adj.kind.as_str(), neg_adj.amount, neg_adj.note.as_str()),
            ("INCOME", 10.0, "잔액 조정")
        );
        Ok(())
    }

    #[test]
    fn dated_cash_and_negative_dates() -> Result<()> {
        use std::str::FromStr;
        let dec = |s: &str| Decimal::from_str(s).unwrap();
        let trades = vec![
            json!({"symbol": "FERN", "type": "BUY", "date": "20261202", "quantity": 2, "pricePerShare": 40, "commission": 1}),
            json!({"symbol": "FERN", "type": "SELL", "date": "20261210", "quantity": 1, "pricePerShare": 50, "commission": 0.5}),
        ];
        let cash = vec![
            json!({"type": "DEPOSIT", "date": "20261201", "quantity": 100}),
            json!({"type": "WITHDRAWAL", "date": "20261205", "quantity": 30}),
            json!({"type": "FEE", "date": "20261212", "quantity": 1}),
        ];
        let divs = vec![Dividend {
            ex_date: "20261206".into(),
            symbol: "FERN".into(),
            shares: dec("2"),
            per_share: dec("5"),
            gross: dec("10"),
        }];
        let series = dated_cash_series(&trades, &cash, &divs)?;
        assert_eq!(
            series,
            vec![
                ("20261201".into(), dec("100")),
                ("20261202".into(), dec("19")),
                ("20261205".into(), dec("-11")),
                ("20261206".into(), dec("-1")),
                ("20261210".into(), dec("48.5")),
                ("20261212".into(), dec("47.5")),
            ]
        );
        // Entry on 20261205 sees 20261205 and 20261206 below zero.
        assert_eq!(
            negative_dates_from(&series, "20261205"),
            vec![
                ("20261205".into(), dec("-11")),
                ("20261206".into(), dec("-1")),
            ]
        );
        // Entry on 20261212 sees no negative dates from 20261212 on.
        assert!(negative_dates_from(&series, "20261212").is_empty());
        Ok(())
    }
}
