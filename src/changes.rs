//! Every change: `plan_*` reads and works it out, `apply_*` writes it and reads it back.
//! A change that got no answer is never sent again.
use crate::{
    Cash, Error, Orders, Plan, Portfolio, Result, Session, Trade, Transaction, View, client, plan,
    session::{cash_rows, find},
    settings,
};
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// Only portfolios with this name start can be dropped whole.
pub const TEST_PREFIX: &str = "TEST ";

#[derive(Clone, Debug, Serialize)]
pub struct PlannedTrade {
    #[serde(flatten)]
    pub trade: Trade,
    /// The commission was worked out from accounts.json, not given.
    pub commission_estimated: bool,
}

/// A symbol's shares in Yahoo against the trade file's `expect`.
#[derive(Clone, Debug, Serialize)]
pub struct Expectation {
    pub symbol: String,
    pub yahoo: f64,
    pub broker: f64,
    pub same: bool,
}

fn expectations(expect: &BTreeMap<String, f64>, rows: &[Value]) -> Result<Vec<Expectation>> {
    expect
        .iter()
        .map(|(symbol, &broker)| {
            let yahoo = plan::shares_decimal(rows, symbol)?;
            Ok(Expectation {
                symbol: symbol.clone(),
                yahoo: yahoo.to_string().parse()?,
                broker,
                same: yahoo == settings::decimal_number(broker)?,
            })
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdditionWarning {
    Oversold {
        symbol: String,
        date: String,
        held: Decimal,
        sold: Decimal,
    },
    AlreadyThereDiffers {
        symbol: String,
        date: String,
        fee_yahoo: Option<Decimal>,
        fee_input: Option<Decimal>,
        note_yahoo: String,
        note_input: String,
    },
}

impl std::fmt::Display for AdditionWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Oversold {
                symbol,
                date,
                held,
                sold,
            } => write!(
                f,
                "{symbol} {date}: selling {sold}, but the ledger has {held} shares before this sale. Check for a short sale or missing history. Yahoo may not credit the sale proceeds."
            ),
            Self::AlreadyThereDiffers {
                symbol,
                date,
                fee_yahoo,
                fee_input,
                note_yahoo,
                note_input,
            } => {
                let fee = |value: &Option<Decimal>| {
                    value.map_or_else(|| "not supplied".into(), |v| v.normalize().to_string())
                };
                write!(
                    f,
                    "{symbol} {date}: already there, but fee or note differs (Yahoo fee {}, note {note_yahoo:?}; input fee {}, note {note_input:?}). Nothing will be overwritten.",
                    fee(fee_yahoo),
                    fee(fee_input)
                )
            }
        }
    }
}

/// The entries of a trade file that a portfolio lacks.
#[derive(Debug, Serialize)]
pub struct Addition {
    pub portfolio: Portfolio,
    pub already_there_trades: usize,
    pub already_there_cash: usize,
    pub trades: Vec<PlannedTrade>,
    pub cash: Vec<Cash>,
    /// Cash last reported by Yahoo, if tracked.
    pub cash_now: Option<f64>,
    /// Reserved for the existing output schema; Yahoo does not quote post-entry cash.
    pub cash_after: Option<f64>,
    /// The shares as they would be after this entry.
    pub expect_after: Vec<Expectation>,
    #[serde(skip)]
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub typed_warnings: Vec<AdditionWarning>,
    #[serde(skip)]
    orders: Orders,
    #[serde(skip)]
    present: Vec<Value>,
    #[serde(skip)]
    limited: bool,
    /// A cash adjustment depends on the exact balance shown at comparison time.
    #[serde(skip)]
    adjustment: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Added {
    pub trades: Vec<PlannedTrade>,
    pub cash: Vec<Cash>,
    /// The shares as read back.
    pub expect: Vec<Expectation>,
    /// The final portfolio if a cash row was verified. A trade-only read returns no balance.
    #[serde(skip)]
    pub cash_read_back: Option<Portfolio>,
}

/// Fields of a transaction to replace; the others stay.
#[derive(Clone, Debug, Default)]
pub struct Fields {
    pub kind: Option<String>,
    /// YYYYMMDD
    pub date: Option<String>,
    /// Shares, or the amount of a cash entry.
    pub quantity: Option<f64>,
    pub price: Option<f64>,
    pub commission: Option<f64>,
    pub note: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Edit {
    pub portfolio: String,
    pub before: Transaction,
    pub after: Transaction,
    #[serde(skip)]
    pub warnings: Vec<String>,
    #[serde(skip)]
    before_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Serialize)]
pub struct Removal {
    pub portfolio: String,
    pub entry: Transaction,
    #[serde(skip)]
    before_counts: BTreeMap<String, usize>,
}

#[derive(Debug, Serialize)]
pub struct SymbolAddition {
    pub portfolio: Portfolio,
    pub symbol: String,
    /// Already listed, so applying writes nothing.
    pub present: bool,
}

#[derive(Debug, Serialize)]
pub struct SymbolRemoval {
    pub portfolio: Portfolio,
    pub symbol: String,
    #[serde(skip)]
    position: String,
}

#[derive(Debug, Serialize)]
pub struct Move {
    pub from: Portfolio,
    pub to: Portfolio,
    pub symbols: Vec<String>,
    pub trades: usize,
    #[serde(skip)]
    position_only: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct PortfolioSettings {
    pub name: Option<String>,
    /// Count cash in the performance figures.
    pub cash_performance: Option<bool>,
    /// Count the portfolio in the account totals.
    pub in_total: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct SettingsChange {
    /// The portfolio as it is.
    pub portfolio: Portfolio,
    /// What would be sent to Yahoo.
    pub request: Value,
    #[serde(skip)]
    wanted: PortfolioSettings,
}

#[derive(Debug, Serialize)]
pub struct NewPortfolio {
    pub name: String,
    pub currency: String,
    /// A test portfolio: left out of the account totals, and droppable.
    pub test: bool,
    #[serde(skip)]
    pub cash_performance: bool,
}

#[derive(Debug, Serialize)]
pub struct TestPortfolio {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
pub struct Reorder {
    /// The portfolio whose symbols are ordered; absent when portfolios are.
    pub portfolio: Option<String>,
    pub now: Vec<String>,
    pub wanted: Vec<String>,
    #[serde(skip)]
    moves: Vec<Value>,
    #[serde(skip)]
    kind: Value,
}

#[derive(Debug, Serialize)]
pub struct ViewWrite {
    /// The view to change; absent for a new one.
    pub id: Option<String>,
    pub name: String,
    /// Column names separated by commas.
    pub columns: String,
    pub now: Option<View>,
    #[serde(skip)]
    before_ids: BTreeSet<String>,
}

#[derive(Debug, Serialize)]
pub struct ViewRemoval {
    pub view: View,
}

fn position(portfolio: &Value, symbol: &str) -> Option<String> {
    let found = portfolio["positions"]
        .as_array()?
        .iter()
        .find(|p| p["symbol"] == symbol)?;
    found["posId"].as_str().map(str::to_owned)
}

/// Symbols of a portfolio in the shown order.
fn listed(portfolio: &Value) -> Vec<String> {
    let mut rows = portfolio["positions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    rows.sort_by_key(|r| r["sortOrder"].as_i64());
    rows.iter()
        .filter_map(|r| r["symbol"].as_str().map(str::to_owned))
        .collect()
}

fn ids_of_kind(all: &[Value], kind: &Value) -> Vec<String> {
    all.iter()
        .filter(|p| p["pfType"] == *kind)
        .filter_map(|p| p["pfId"].as_str().map(str::to_owned))
        .collect()
}

fn trade_to_row(t: &Trade) -> Value {
    let mut row = json!({
        "symbol": t.symbol,
        "type": t.kind,
        "date": t.date,
        "quantity": t.quantity,
        "pricePerShare": t.price,
        "comment": t.note,
    });
    if let Some(fee) = t.commission {
        row["commission"] = json!(fee);
    }
    row
}

fn cash_to_row(c: &Cash) -> Value {
    json!({
        "positionId": "cash",
        "type": c.kind,
        "date": c.date,
        "quantity": c.amount,
        "currency": c.currency,
        "comment": c.note,
    })
}

const TRANSACTION: &str = "/ws/portfolio-api/v1/portfolio/transaction";

// Counted IDs can shift. Preflight verifies ID and content; read-back verifies the
// complete multiset of entry contents independently of how Yahoo labels survivors.
fn cash_row(row: &Value) -> bool {
    row["positionId"].as_str().is_none_or(|p| p == "cash") && row["symbol"].is_null()
}

fn row_content(row: &Value) -> String {
    let number = |field: &str| {
        settings::decimal(&row[field])
            .map(|n| json!(n.normalize().to_string()))
            .unwrap_or_else(|_| row[field].clone())
    };
    json!([
        if cash_row(row) {
            json!("cash")
        } else {
            row["positionId"].clone()
        },
        row["symbol"],
        row["type"],
        row["date"],
        number("quantity"),
        number("pricePerShare"),
        number("commission"),
        row["currency"],
        row["comment"].as_str().unwrap_or(""),
    ])
    .to_string()
}

fn select_row<'a>(rows: &'a [Value], id: &str, expected: Option<&Value>) -> Result<&'a Value> {
    let mut found = rows.iter().filter(|row| {
        row["id"] == id && expected.is_none_or(|before| row["positionId"] == before["positionId"])
    });
    let row = found
        .next()
        .ok_or("no such transaction; review the current entries")?;
    if found.next().is_some() {
        return Err(
            "That transaction ID is not unique. Choose it by number in the Review menu.".into(),
        );
    }
    if expected.is_some_and(|before| row_content(row) != row_content(before)) {
        return Err(
            "The entry changed since it was listed. Nothing was written; open the list again."
                .into(),
        );
    }
    Ok(row)
}

fn counts<'a>(
    rows: impl IntoIterator<Item = &'a Value>,
    key: impl Fn(&Value) -> String,
) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for row in rows {
        *counts.entry(key(row)).or_default() += 1;
    }
    counts
}

fn content_counts(rows: &[Value]) -> BTreeMap<String, usize> {
    counts(rows, row_content)
}

fn snapshot<'a>(rows: impl IntoIterator<Item = &'a Value>) -> BTreeMap<String, usize> {
    counts(rows, |row| json!([row["id"], row_content(row)]).to_string())
}

fn new_rows<'a>(before: &[Value], after: &'a [Value]) -> Option<Vec<&'a Value>> {
    let mut old = content_counts(before);
    let mut added = Vec::new();
    for row in after {
        if let Some(n) = old.get_mut(&row_content(row)).filter(|n| **n > 0) {
            *n -= 1;
        } else {
            added.push(row);
        }
    }
    old.values().all(|n| *n == 0).then_some(added)
}

// Compare editable inputs only. Quotes, performance, timestamps, cash balance, and
// position/lot decorations can all move without a person changing the entries.
pub(crate) fn same_portfolio(before: &Value, after: &Value) -> Result<bool> {
    let fields = |pf: &Value| {
        json!([
            pf["pfId"],
            pf["pfName"],
            pf["baseCurrency"],
            pf["cashCurrency"],
            pf["cashPerformanceSettings"]["mode"],
        ])
    };
    let positions = |pf: &Value| {
        counts(pf["positions"].as_array().into_iter().flatten(), |p| {
            json!([p["symbol"], p["posId"]]).to_string()
        })
    };
    Ok(fields(before) == fields(after)
        && positions(before) == positions(after)
        && snapshot(&cash_rows(before)?) == snapshot(&cash_rows(after)?))
}

struct TradePost {
    planned: PlannedTrade,
    place: String,
}

fn read_trade(post: &TradePost, row: &Value) -> Option<TradePost> {
    let t = &post.planned.trade;
    let mut wanted = trade_to_row(t);
    wanted["positionId"] = json!(post.place);
    wanted["currency"] = row["currency"].clone(); // Not requested on trades.
    if t.commission.is_none() {
        wanted["commission"] = row["commission"].clone();
    }
    if row_content(row) != row_content(&wanted) {
        return None;
    }
    let mut planned = post.planned.clone();
    planned.trade.commission = if row["commission"].is_null() {
        None
    } else {
        Some(
            settings::decimal(&row["commission"])
                .ok()?
                .to_string()
                .parse()
                .ok()?,
        )
    };
    planned.trade.note = row["comment"].as_str().unwrap_or_default().to_owned();
    Some(TradePost {
        planned,
        place: post.place.clone(),
    })
}

fn read_cash(cash: &Cash, row: &Value) -> Option<Cash> {
    let amount = settings::decimal(&row["quantity"]).ok()?.abs();
    if amount != settings::decimal_number(cash.amount).ok()? {
        return None;
    }
    let mut wanted = cash_to_row(cash);
    wanted["quantity"] = row["quantity"].clone(); // Yahoo may represent an outflow as signed.
    if row_content(row) != row_content(&wanted) {
        return None;
    }
    let mut saved = cash.clone();
    saved.note = row["comment"].as_str().unwrap_or_default().to_owned();
    saved.amount = amount.to_string().parse().ok()?;
    Some(saved)
}

struct PendingRows<T> {
    before: Vec<Value>,
    pending: Vec<T>,
    saved: Vec<T>,
}

impl<T> PendingRows<T> {
    fn new(before: Vec<Value>) -> Self {
        Self {
            before,
            pending: vec![],
            saved: vec![],
        }
    }

    fn checkpoint(
        &mut self,
        after: Vec<Value>,
        label: &str,
        progress: &crate::WriteProgress,
        unspecified: impl Fn(&T) -> bool,
        read: impl Fn(&T, &Value) -> Option<T>,
    ) -> Result<()> {
        let mut new = new_rows(&self.before, &after).ok_or_else(|| {
            Error::not_read_back("previous entries changed during the batch; review the portfolio")
        })?;
        let mut order: Vec<_> = (0..self.pending.len()).collect();
        // Reserve explicit matches before permitting a server-assigned commission.
        order.sort_by_key(|&i| unspecified(&self.pending[i]));
        let mut saved: Vec<_> = (0..order.len()).map(|_| None).collect();
        for i in order {
            if let Some((j, actual)) = new
                .iter()
                .enumerate()
                .find_map(|(j, row)| read(&self.pending[i], row).map(|row| (j, row)))
            {
                saved[i] = Some(actual);
                new.swap_remove(j);
            }
        }
        let confirmed = saved.iter().flatten().count();
        let expected = self.pending.len();
        progress.confirm(confirmed);
        self.saved.extend(saved.into_iter().flatten());
        self.pending.clear();
        if confirmed != expected || !new.is_empty() {
            let message = match (label, expected) {
                ("trade", 1) => "could not confirm one new trade; check the portfolio".to_owned(),
                ("cash", 1) => "a cash entry was not read back; check the portfolio".to_owned(),
                _ => format!(
                    "read back {confirmed} of {expected} new {label} entries, or found unexpected entries; check the portfolio"
                ),
            };
            return Err(Error::not_read_back(message));
        }
        self.before = after;
        Ok(())
    }
}

struct EntryBatch {
    trades: PendingRows<TradePost>,
    cash: PendingRows<Cash>,
    cash_read_back: Option<Portfolio>,
    first_checked: bool,
}

enum BatchEntry {
    Trade(TradePost),
    Cash(Cash),
}

fn unrecognized() -> Error {
    Error::UnknownResult("Yahoo's response was unclear and the change could not be verified. Check the portfolio before trying again.".into())
}

impl EntryBatch {
    fn new(trades: Vec<Value>, cash: Vec<Value>) -> Self {
        Self {
            trades: PendingRows::new(trades),
            cash: PendingRows::new(cash),
            cash_read_back: None,
            first_checked: false,
        }
    }

    fn read_back(&mut self, session: &mut Session, id: &str) -> Result<()> {
        let trades = if self.trades.pending.is_empty() {
            Ok(())
        } else {
            session.raw_transactions(id).and_then(|after| {
                self.trades.checkpoint(
                    after,
                    "trade",
                    &session.client.progress,
                    |p| p.planned.trade.commission.is_none(),
                    read_trade,
                )
            })
        };
        if trades.as_ref().is_err_and(|e| e.ends_the_session()) {
            return trades;
        }
        let cash = if self.cash.pending.is_empty() {
            Ok(())
        } else {
            session.portfolio(id).and_then(|portfolio| {
                self.cash.checkpoint(
                    cash_rows(&portfolio.raw)?,
                    "cash",
                    &session.client.progress,
                    |_| false,
                    read_cash,
                )?;
                self.cash_read_back = Some(portfolio);
                Ok(())
            })
        };
        trades.and(cash)
    }

    fn stop(&mut self, session: &mut Session, id: &str, error: Error) -> Error {
        if !error.ends_the_session() {
            let _ = self.read_back(session, id);
        }
        error
    }

    fn post(&mut self, session: &mut Session, id: &str, entry: BatchEntry) -> Result<()> {
        let body = match &entry {
            BatchEntry::Trade(post) => post.planned.trade.body(id, &post.place),
            BatchEntry::Cash(cash) => cash.body(id),
        };
        let before = session.write_progress().attempted;
        let reply = session.client.change("POST", TRANSACTION, Some(&body));
        if session.write_progress().attempted != before {
            match entry {
                BatchEntry::Trade(post) => self.trades.pending.push(post),
                BatchEntry::Cash(cash) => self.cash.pending.push(cash),
            }
        }
        match reply {
            Ok(true) if self.first_checked => return Ok(()),
            Ok(true) => self.read_back(session, id)?,
            Ok(false) => self.read_back(session, id).map_err(|e| {
                if e.ends_the_session() {
                    e
                } else {
                    unrecognized()
                }
            })?,
            Err(error @ Error::UnknownResult(_))
                if session.write_progress().attempted != before =>
            {
                // A lost response never causes another POST. Only the exact new row can confirm it.
                if let Err(check) = self.read_back(session, id) {
                    return Err(if check.ends_the_session() {
                        check
                    } else {
                        error
                    });
                }
            }
            Err(error) => return Err(self.stop(session, id, error)),
        }
        self.first_checked = true;
        Ok(())
    }
}

fn check_listed(listed: &[Transaction], now: &BTreeMap<String, usize>) -> Result<()> {
    if &snapshot(listed.iter().map(|t| &t.raw)) != now {
        return Err(
            "The entries changed since they were listed. Nothing was written; open the list again."
                .into(),
        );
    }
    Ok(())
}

fn replace_content(
    rows: &[Value],
    before: &Value,
    after: Option<&Value>,
) -> BTreeMap<String, usize> {
    let mut counts = content_counts(rows);
    let key = row_content(before);
    if let Some(count) = counts.get_mut(&key) {
        *count -= 1;
        if *count == 0 {
            counts.remove(&key);
        }
    }
    if let Some(row) = after {
        *counts.entry(row_content(row)).or_default() += 1;
    }
    counts
}

impl Session {
    fn all_rows(&mut self, portfolio: &str, trade_last: bool) -> Result<Vec<Value>> {
        let (mut trades, cash) = if trade_last {
            let cash = self.raw_cash(portfolio)?;
            (self.raw_transactions(portfolio)?, cash)
        } else {
            (self.raw_transactions(portfolio)?, self.raw_cash(portfolio)?)
        };
        trades.extend(cash);
        Ok(trades)
    }

    fn write_entry<T>(
        &mut self,
        method: &str,
        path: &str,
        body: Option<&Value>,
        verify: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let before = self.write_progress().attempted;
        let error = match self.client.change(method, path, body) {
            Ok(true) => None,
            Ok(false) => Some(unrecognized()),
            Err(e) if e.ends_the_session() || self.write_progress().attempted == before => {
                return Err(e);
            }
            Err(e) => Some(e),
        };
        match verify(self) {
            Ok(saved) => {
                self.client.progress.confirm(1);
                Ok(saved)
            }
            Err(check) if check.ends_the_session() => Err(check),
            Err(check) => Err(error.unwrap_or(check)),
        }
    }

    fn insert_position(&mut self, id: &str, symbol: &str, order: usize) -> Result<Value> {
        let before = self.changes_sent();
        let uncertain = match self.operations(
            id,
            vec![json!({"operation": "position_insert", "symbol": symbol, "sortOrder": order})],
        ) {
            Ok(known) => (!known).then(unrecognized),
            Err(error @ Error::UnknownResult(_)) if self.changes_sent() != before => Some(error),
            Err(error) => return Err(error),
        };
        let portfolio = self.raw_portfolio(id)?;
        if position(&portfolio, symbol).is_none() {
            return Err(
                uncertain.unwrap_or_else(|| Error::not_read_back("Yahoo did not add the symbol"))
            );
        }
        Ok(portfolio)
    }

    pub(crate) fn add_cash_batch(
        &mut self,
        id: &str,
        before: Vec<Value>,
        cash: Vec<Cash>,
    ) -> Result<Vec<Cash>> {
        let mut batch = EntryBatch::new(vec![], before);
        for entry in cash {
            batch.post(self, id, BatchEntry::Cash(entry))?;
        }
        batch.read_back(self, id)?;
        Ok(batch.cash.saved)
    }

    /// What a trade file asks for and the portfolio lacks, at most `limit` entries.
    pub fn plan_add(&mut self, orders: &Orders, limit: Option<usize>) -> Result<Plan<Addition>> {
        self.plan_add_with_repeats(orders, limit, |_| Ok(false))
    }

    /// Ask about each existing match, in input order. A true answer plans one
    /// additional entry. Files should use `plan_add` to remain safe to rerun.
    pub fn plan_add_with_repeats(
        &mut self,
        orders: &Orders,
        limit: Option<usize>,
        mut repeat: impl FnMut(&Transaction) -> Result<bool>,
    ) -> Result<Plan<Addition>> {
        plan::check(orders)?;
        let id = orders.portfolio.as_str();
        let portfolio = self.raw_portfolio(id)?;
        let present = self.raw_transactions(id)?;
        let cash_before = cash_rows(&portfolio)?;
        let mut again = |row: &Value| repeat(&Transaction::new(row.clone()));
        let (trades, mut typed_warnings) = plan::missing(&orders.trades, &present, &mut again)?;
        let (cash, cash_warnings) = plan::missing_cash(&orders.cash, &cash_before, again)?;
        typed_warnings.extend(cash_warnings);
        let already_there_trades = orders.trades.len() - trades.len();
        let already_there_cash = orders.cash.len() - cash.len();
        let mut left = limit.unwrap_or(usize::MAX);
        // A limited preview still selects the first writes, but displays them as entered.
        let trades = if trades.len() > left {
            let mut rows: Vec<_> = trades.into_iter().enumerate().collect();
            rows.sort_by(|(_, a), (_, b)| a.send_order().cmp(&b.send_order()));
            rows.truncate(left);
            rows.sort_unstable_by_key(|(index, _)| *index);
            rows.into_iter().map(|(_, trade)| trade).collect()
        } else {
            trades
        };
        typed_warnings.extend(plan::oversold(&trades, &present)?);
        let account = settings::load(&self.paths, self.profile(), id)?;
        let trades = trades
            .into_iter()
            .map(|mut trade| {
                let mut commission_estimated = false;
                if let (None, Some(s)) = (trade.commission, account.as_ref()) {
                    trade.commission = Some(settings::estimate(
                        &trade,
                        s,
                        portfolio["baseCurrency"].as_str(),
                    )?);
                    commission_estimated = true;
                }
                Ok(PlannedTrade {
                    trade,
                    commission_estimated,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        left -= trades.len();
        let cash: Vec<_> = cash.into_iter().take(left).collect();
        let out_dates: Vec<String> = cash
            .iter()
            .filter(|c| matches!(c.kind.as_str(), "WITHDRAWAL" | "FEE"))
            .map(|c| c.date.clone())
            .collect();
        let mut after = present.clone();
        after.extend(trades.iter().map(|t| trade_to_row(&t.trade)));
        let mut warnings: Vec<_> = typed_warnings.iter().map(ToString::to_string).collect();
        if !out_dates.is_empty() {
            let mut all_cash = cash_before.clone();
            all_cash.extend(cash.iter().map(cash_to_row));
            let history = if portfolio["cashPerformanceSettings"]["mode"] == "OFF" {
                &[][..]
            } else {
                &after
            };
            warnings.extend(self.negative_cash(&portfolio, history, &all_cash, &out_dates)?);
        }
        let cash_now = portfolio["cashPosition"].as_f64();
        Ok(self.plan(Addition {
            portfolio: Portfolio::new(portfolio),
            already_there_trades,
            already_there_cash,
            expect_after: expectations(&orders.expect, &after)?,
            trades,
            cash,
            cash_now,
            cash_after: None,
            warnings,
            typed_warnings,
            orders: orders.clone(),
            present,
            limited: limit.is_some(),
            adjustment: false,
        }))
    }

    /// A one-row adjustment is meaningful only while the compared balances still hold.
    pub fn plan_cash_adjustment(
        &mut self,
        before: &crate::Balance,
        cash: Cash,
    ) -> Result<Plan<Addition>> {
        let orders = Orders {
            portfolio: before.portfolio.id.clone(),
            cash: vec![cash],
            trades: vec![],
            expect: BTreeMap::new(),
        };
        let mut plan = self.plan_add_with_repeats(&orders, None, |_| Ok(true))?;
        let now = self.balance_from(plan.portfolio.clone(), Some(&plan.present))?;
        if !same_portfolio(&before.portfolio.raw, &now.portfolio.raw)?
            || now.portfolio.is_watchlist()
            || now.portfolio.cash_currency() != Some(orders.cash[0].currency.as_str())
            || now.cash.is_none()
            || now.cash != before.cash
            || now.shares != before.shares
        {
            return Err(
                "The portfolio changed since comparison. Compare again before adjusting cash."
                    .into(),
            );
        }
        plan.body.adjustment = true;
        Ok(plan)
    }

    /// Enters the planned rows and reads them back. Without `limit`, shares that differ from
    /// `expect` are an [`Error::SharesDiffer`], with everything entered.
    pub fn apply_add(&mut self, plan: Plan<Addition>) -> Result<Added> {
        self.apply_add_with_progress(plan, |_, _| {})
    }

    /// As `apply_add`, calling `starting` with the 1-based row number and total
    /// before each entry. A started row is not yet confirmed.
    pub fn apply_add_with_progress(
        &mut self,
        plan: Plan<Addition>,
        mut starting: impl FnMut(usize, usize),
    ) -> Result<Added> {
        let mut add = self.take(plan)?;
        add.trades
            .sort_by(|a, b| a.trade.send_order().cmp(&b.trade.send_order()));
        let id = add.orders.portfolio.as_str();
        let mut batch = EntryBatch::new(add.present, vec![]);
        if !add.trades.is_empty() || !add.cash.is_empty() {
            self.client.prepare_change()?;
            let current = self.raw_transactions(id)?;
            let mut portfolio = self.raw_portfolio(id)?;
            if !same_portfolio(&add.portfolio.raw, &portfolio)?
                || snapshot(&current) != snapshot(&batch.trades.before)
                || (add.adjustment
                    && portfolio["cashPosition"] != add.portfolio.raw["cashPosition"])
            {
                return Err("The portfolio changed since the preview. Nothing was written; review it again.".into());
            }
            batch.trades.before = current;
            batch.cash.before = cash_rows(&portfolio)?;
            let trade_count = add.trades.len();
            let total = trade_count + add.cash.len();
            for (i, planned) in add.trades.into_iter().enumerate() {
                starting(i + 1, total);
                let symbol = &planned.trade.symbol;
                if position(&portfolio, symbol).is_none() {
                    let order = portfolio["positions"].as_array().map_or(0, Vec::len);
                    portfolio = self
                        .insert_position(id, symbol, order)
                        .map_err(|e| batch.stop(self, id, e))?;
                }
                let place = position(&portfolio, symbol)
                    .ok_or_else(|| batch.stop(self, id, "Yahoo did not add the symbol".into()))?;
                batch.post(self, id, BatchEntry::Trade(TradePost { planned, place }))?;
            }
            for (i, entry) in add.cash.into_iter().enumerate() {
                starting(trade_count + i + 1, total);
                batch.post(self, id, BatchEntry::Cash(entry))?;
            }
            batch.read_back(self, id)?;
        }
        let added = Added {
            expect: expectations(&add.orders.expect, &batch.trades.before)?,
            trades: batch
                .trades
                .saved
                .into_iter()
                .map(|post| post.planned)
                .collect(),
            cash: batch.cash.saved,
            cash_read_back: batch.cash_read_back,
        };
        if !add.limited && added.expect.iter().any(|e| !e.same) {
            return Err(Error::SharesDiffer(Box::new(added)));
        }
        Ok(added)
    }

    pub fn plan_edit(&mut self, portfolio: &str, id: &str, new: &Fields) -> Result<Plan<Edit>> {
        self.plan_edit_matching(portfolio, id, None, new)
    }

    pub fn plan_edit_entry(
        &mut self,
        portfolio: &str,
        entry: &Transaction,
        listed: &[Transaction],
        new: &Fields,
    ) -> Result<Plan<Edit>> {
        let id = entry.id.as_deref().ok_or("the transaction has no id")?;
        let plan = self.plan_edit_matching(portfolio, id, Some(&entry.raw), new)?;
        check_listed(listed, &plan.before_counts)?;
        Ok(plan)
    }

    fn plan_edit_matching(
        &mut self,
        portfolio: &str,
        id: &str,
        expected: Option<&Value>,
        new: &Fields,
    ) -> Result<Plan<Edit>> {
        let trades = self.raw_transactions(portfolio)?;
        let pf = self.raw_portfolio(portfolio)?;
        let cash_before = cash_rows(&pf)?;
        let mut rows = trades.clone();
        rows.extend(cash_before.clone());
        let old = select_row(&rows, id, expected)?;
        let row = plan::edited(
            old,
            &[
                ("type", new.kind.clone().map(Value::from)),
                ("date", new.date.clone().map(Value::from)),
                ("quantity", new.quantity.map(Value::from)),
                ("pricePerShare", new.price.map(Value::from)),
                ("commission", new.commission.map(Value::from)),
                ("comment", new.note.clone().map(Value::from)),
            ],
        )?;
        let is_cash = row["positionId"].as_str().is_none_or(|p| p == "cash");
        let is_out = matches!(row["type"].as_str(), Some("WITHDRAWAL" | "FEE"));
        let mut warnings = Vec::new();
        if is_cash && is_out {
            let updated: Vec<Value> = cash_before
                .iter()
                .map(|r| {
                    if r["id"] == id {
                        row.clone()
                    } else {
                        r.clone()
                    }
                })
                .collect();
            let dates = row["date"]
                .as_str()
                .map(|d| vec![d.to_owned()])
                .unwrap_or_default();
            let history = if pf["cashPerformanceSettings"]["mode"] == "OFF" {
                &[][..]
            } else {
                &trades
            };
            warnings = self.negative_cash(&pf, history, &updated, &dates)?;
        }
        Ok(self.plan(Edit {
            portfolio: portfolio.to_owned(),
            before: Transaction::new(old.clone()),
            after: Transaction::new(row),
            warnings,
            before_counts: snapshot(&rows),
        }))
    }

    /// Returns the changed row after seeing its contents in the read-back.
    pub fn apply_edit(&mut self, plan: Plan<Edit>) -> Result<Transaction> {
        let mut edit = self.take(plan)?;
        let id = edit
            .before
            .id
            .as_deref()
            .ok_or("the transaction has no id")?;
        self.client.prepare_change()?;
        let trade = !cash_row(&edit.before.raw);
        let current = self.all_rows(&edit.portfolio, trade)?;
        let before = select_row(&current, id, Some(&edit.before.raw))?;
        if snapshot(&current) != edit.before_counts {
            return Err("The entries changed since the preview. Nothing was written; review the current list.".into());
        }
        let key = row_content(&edit.after.raw);
        if key == row_content(before) {
            return Ok(Transaction::new(before.clone()));
        }
        let wanted = replace_content(&current, before, Some(&edit.after.raw));
        self.write_entry(
            "PUT",
            TRANSACTION,
            Some(&plan::edit_body(&edit.portfolio, &edit.after.raw)),
            |session| {
                let after = session.all_rows(&edit.portfolio, trade)?;
                if content_counts(&after) != wanted {
                    return Err(Error::not_read_back(
                        "the change was not read back; check the portfolio",
                    ));
                }
                let mut matches = after.into_iter().filter(|t| row_content(t) == key);
                let first = matches.next();
                if let Some(found) = first
                    .filter(|t| t["id"] == id)
                    .or_else(|| matches.find(|t| t["id"] == id))
                {
                    return Ok(Transaction::new(found));
                }
                edit.after.id = None; // Contents confirmed, but a reused ID cannot be attributed.
                Ok(edit.after)
            },
        )
    }

    pub fn plan_delete(&mut self, portfolio: &str, id: &str) -> Result<Plan<Removal>> {
        self.plan_delete_matching(portfolio, id, None)
    }

    pub fn plan_delete_entry(
        &mut self,
        portfolio: &str,
        entry: &Transaction,
        listed: &[Transaction],
    ) -> Result<Plan<Removal>> {
        let id = entry.id.as_deref().ok_or("the transaction has no id")?;
        let plan = self.plan_delete_matching(portfolio, id, Some(&entry.raw))?;
        check_listed(listed, &plan.before_counts)?;
        Ok(plan)
    }

    fn plan_delete_matching(
        &mut self,
        portfolio: &str,
        id: &str,
        expected: Option<&Value>,
    ) -> Result<Plan<Removal>> {
        let rows = self.all_rows(portfolio, false)?;
        let row = select_row(&rows, id, expected)?;
        Ok(self.plan(Removal {
            portfolio: portfolio.to_owned(),
            entry: Transaction::new(row.clone()),
            before_counts: snapshot(&rows),
        }))
    }

    /// Returns the removed entry after verifying the surviving contents and count.
    pub fn apply_delete(&mut self, plan: Plan<Removal>) -> Result<Transaction> {
        let removal = self.take(plan)?;
        let row = &removal.entry.raw;
        let id = row["id"].as_str().ok_or("the transaction has no id")?;
        self.client.prepare_change()?;
        let trade = !cash_row(row);
        let current = self.all_rows(&removal.portfolio, trade)?;
        let before = select_row(&current, id, Some(row))?;
        if snapshot(&current) != removal.before_counts {
            return Err("The entries changed since the preview. Nothing was written; review the current list.".into());
        }
        let wanted = replace_content(&current, before, None);
        let place = row["positionId"]
            .as_str()
            .filter(|p| *p != "cash")
            .map(|p| format!("&positionId={}", client::encoded(p)))
            .unwrap_or_default();
        self.write_entry(
            "DELETE",
            &format!("{TRANSACTION}?pfId={}{place}&id={}", client::encoded(&removal.portfolio), client::encoded(id)),
            None,
            |session| {
                let after = content_counts(&session.all_rows(&removal.portfolio, trade)?);
                if after != wanted {
                    return Err(Error::not_read_back("the surviving entries did not match the planned deletion; review them before retrying"));
                }
                Ok(removal.entry)
            },
        )
    }

    pub fn plan_add_symbol(
        &mut self,
        portfolio: &str,
        symbol: &str,
    ) -> Result<Plan<SymbolAddition>> {
        let found = self.raw_portfolio(portfolio)?;
        let present = position(&found, symbol).is_some();
        Ok(self.plan(SymbolAddition {
            portfolio: Portfolio::new(found),
            symbol: symbol.to_owned(),
            present,
        }))
    }

    pub fn apply_add_symbol(&mut self, plan: Plan<SymbolAddition>) -> Result<()> {
        let add = self.take(plan)?;
        if add.present {
            return Ok(());
        }
        let id = add.portfolio.id.as_str();
        let order = add.portfolio.positions.len();
        self.insert_position(id, &add.symbol, order).map(|_| ())
    }

    pub fn plan_remove_symbol(
        &mut self,
        portfolio: &str,
        symbol: &str,
    ) -> Result<Plan<SymbolRemoval>> {
        let found = self.raw_portfolio(portfolio)?;
        let place = position(&found, symbol).ok_or("no such symbol")?;
        let trades = self
            .raw_transactions(portfolio)?
            .iter()
            .filter(|t| t["symbol"] == symbol)
            .count();
        if trades > 0 {
            return Err(format!("{symbol} has {trades} trades; delete or move them first").into());
        }
        Ok(self.plan(SymbolRemoval {
            portfolio: Portfolio::new(found),
            symbol: symbol.to_owned(),
            position: place,
        }))
    }

    pub fn apply_remove_symbol(&mut self, plan: Plan<SymbolRemoval>) -> Result<()> {
        let removal = self.take(plan)?;
        let id = removal.portfolio.id.as_str();
        self.operations(
            id,
            vec![json!({"operation": "position_delete", "posId": removal.position})],
        )?;
        if position(&self.raw_portfolio(id)?, &removal.symbol).is_some() {
            return Err(Error::not_read_back("the symbol is still there"));
        }
        Ok(())
    }

    fn count_of(&mut self, portfolio: &str, symbols: &[String]) -> Result<usize> {
        Ok(self
            .raw_transactions(portfolio)?
            .iter()
            .filter(|t| symbols.iter().any(|s| t["symbol"] == s.as_str()))
            .count())
    }

    pub fn plan_move(&mut self, from: &str, to: &str, symbols: &[String]) -> Result<Plan<Move>> {
        let all = self.raw_portfolios()?;
        let (source, target) = (find(&all, from)?, find(&all, to)?);
        for symbol in symbols {
            position(&source, symbol).ok_or_else(|| format!("{from} has no {symbol}"))?;
            if position(&target, symbol).is_some() {
                return Err(format!("{to} has {symbol} already").into());
            }
        }
        let rows = self.raw_transactions(from)?;
        let trades = rows
            .iter()
            .filter(|t| symbols.iter().any(|s| t["symbol"] == s.as_str()))
            .count();
        let position_only = symbols
            .iter()
            .filter(|s| !rows.iter().any(|t| t["symbol"] == s.as_str()))
            .cloned()
            .collect();
        Ok(self.plan(Move {
            from: Portfolio::new(source),
            to: Portfolio::new(target),
            symbols: symbols.to_vec(),
            trades,
            position_only,
        }))
    }

    pub fn apply_move(&mut self, plan: Plan<Move>) -> Result<()> {
        let change = self.take(plan)?;
        let (from, to) = (change.from.id.as_str(), change.to.id.as_str());
        self.client.change(
            "POST",
            "/ws/portfolio-api/v1/portfolio/position/move",
            Some(&json!({"fromPfId": from, "toPfId": to, "symbols": change.symbols})),
        )?;
        let left = self.count_of(from, &change.symbols)?;
        let now = self.count_of(to, &change.symbols)?;
        if left != 0 || now != change.trades {
            return Err(Error::not_read_back(format!(
                "{left} trades stayed and {now} arrived; check both"
            )));
        }
        if !change.position_only.is_empty() {
            let all = self.raw_portfolios()?;
            let source = listed(&find(&all, from)?);
            let target = listed(&find(&all, to)?);
            if change
                .position_only
                .iter()
                .any(|symbol| source.contains(symbol) || !target.contains(symbol))
            {
                return Err(Error::not_read_back(
                    "the listed symbol was not found at its destination; check both portfolios",
                ));
            }
        }
        Ok(())
    }

    pub fn plan_settings(
        &mut self,
        portfolio: &str,
        wanted: &PortfolioSettings,
    ) -> Result<Plan<SettingsChange>> {
        let mut request = json!({"operation": "portfolio_update"});
        if let Some(v) = &wanted.name {
            request["pfName"] = json!(v);
        }
        if let Some(on) = wanted.cash_performance {
            request["cashPerformanceSettings"] = json!({ "mode": mode(on) });
        }
        if let Some(v) = wanted.in_total {
            request["includeInTotalCalculation"] = json!(v);
        }
        if request.as_object().is_none_or(|c| c.len() == 1) {
            return Err("nothing to change".into());
        }
        let found = self.raw_portfolio(portfolio)?;
        Ok(self.plan(SettingsChange {
            portfolio: Portfolio::new(found),
            request,
            wanted: wanted.clone(),
        }))
    }

    /// Returns the portfolio as read back.
    pub fn apply_settings(&mut self, plan: Plan<SettingsChange>) -> Result<Portfolio> {
        let change = self.take(plan)?;
        let id = change.portfolio.id.as_str();
        self.operations(id, vec![change.request.clone()])?;
        let now = self.portfolio(id)?;
        let wanted = change.wanted;
        if wanted.name.is_some_and(|v| now.raw["pfName"] != v.as_str())
            || wanted
                .cash_performance
                .is_some_and(|v| now.raw["cashPerformanceSettings"]["mode"] != mode(v))
            || wanted
                .in_total
                .is_some_and(|v| now.raw["includeInTotalCalculation"] != v)
        {
            return Err(Error::NotReadBack {
                message: "the settings were not read back".to_owned(),
                found: Some(Box::new(now)),
            });
        }
        Ok(now)
    }

    pub fn plan_create(&mut self, name: &str, currency: &str) -> Result<Plan<NewPortfolio>> {
        self.plan_create_with_cash(name, currency, true)
    }

    /// Choose whether trades change the Yahoo cash balance, independently of account totals.
    pub fn plan_create_with_cash(
        &mut self,
        name: &str,
        currency: &str,
        cash_performance: bool,
    ) -> Result<Plan<NewPortfolio>> {
        self.plan_new(name.to_owned(), currency, false, cash_performance)
    }

    /// An empty portfolio named `TEST name`, to try a new kind of change on.
    pub fn plan_create_test(&mut self, name: &str) -> Result<Plan<NewPortfolio>> {
        self.plan_new(format!("{TEST_PREFIX}{name}"), "USD", true, false)
    }

    fn plan_new(
        &mut self,
        name: String,
        currency: &str,
        test: bool,
        cash_performance: bool,
    ) -> Result<Plan<NewPortfolio>> {
        if self
            .raw_portfolios()?
            .iter()
            .any(|p| p["pfName"] == name.as_str())
        {
            return Err(format!("{name} exists already").into());
        }
        Ok(self.plan(NewPortfolio {
            name,
            currency: currency.to_owned(),
            test,
            cash_performance,
        }))
    }

    /// Returns the new portfolio.
    pub fn apply_create(&mut self, plan: Plan<NewPortfolio>) -> Result<Portfolio> {
        let new = self.take(plan)?;
        let user = self.client.user()?.to_owned();
        let body = json!({"operations": [{"baseCurrency": new.currency, "cashCurrency": new.currency, "defaultPf": false,
            "operation": "portfolio_update", "pfName": new.name, "pfType": "MANUAL_PORTFOLIO",
            "hasMigratedToNewModel": true, "betaVersion": 1,
            "cashPerformanceSettings": {"mode": mode(new.cash_performance)},
            "includeInTotalCalculation": !new.test}],
            "parameters": {"fullResponse": true, "userId": user, "userIdType": "guid"}});
        self.client.change(
            "POST",
            &format!("/v6/finance/portfolio/update?method=create&userId={user}"),
            Some(&body),
        )?;
        self.raw_portfolios()?
            .into_iter()
            .find(|p| p["pfName"] == new.name.as_str() && p["baseCurrency"] == new.currency.as_str()
                && p["cashPerformanceSettings"]["mode"] == mode(new.cash_performance))
            .map(Portfolio::new)
            .ok_or_else(|| Error::not_read_back("could not confirm the new portfolio, its currency and cash setting; check Yahoo before trying again"))
    }

    /// Refuses every portfolio whose name does not start with [`TEST_PREFIX`].
    pub fn plan_drop_test(&mut self, portfolio: &str) -> Result<Plan<TestPortfolio>> {
        let found = self.raw_portfolio(portfolio)?;
        let name = found["pfName"].as_str().unwrap_or("");
        if !name.starts_with(TEST_PREFIX) {
            return Err(format!("{name} is not a test portfolio").into());
        }
        Ok(self.plan(TestPortfolio {
            id: portfolio.to_owned(),
            name: name.to_owned(),
        }))
    }

    pub fn apply_drop_test(&mut self, plan: Plan<TestPortfolio>) -> Result<()> {
        let test = self.take(plan)?;
        self.client.prepare_change()?;
        let trades = self.raw_transactions(&test.id)?;
        let found = self.raw_portfolio(&test.id)?;
        let cash_empty = found["cashPosition"].is_null()
            || settings::decimal(&found["cashPosition"]).is_ok_and(|n| n.is_zero());
        if found["pfName"] != test.name
            || !test.name.starts_with(TEST_PREFIX)
            || !found["positions"].is_array()
            || !trades.is_empty()
            || !cash_rows(&found)?.is_empty()
            || !cash_empty
        {
            return Err(
                "The test portfolio changed or is not empty. Nothing was deleted; review it again."
                    .into(),
            );
        }
        if let Some(symbol) = found["positions"][0]["symbol"].as_str() {
            return Err(format!("Nothing was deleted. A symbol remains without trades. Preview its removal with yhfolio remove-symbol {} {} and add --apply only if correct, then retry drop-test.", test.id, symbol.escape_debug()).into());
        }
        if !found["positions"].as_array().is_some_and(Vec::is_empty) {
            return Err("Nothing was deleted. Review the remaining symbols in Yahoo.".into());
        }
        let user = self.client.user()?.to_owned();
        self.client.change(
            "DELETE",
            &format!(
                "/v6/finance/portfolio?pfId={}&userId={user}",
                client::encoded(&test.id)
            ),
            None,
        )?;
        if self
            .raw_portfolios()?
            .iter()
            .any(|p| p["pfId"] == test.id.as_str())
        {
            return Err(Error::not_read_back("the portfolio is still there"));
        }
        Ok(())
    }

    /// The given symbols first, in this order; the others keep theirs.
    pub fn plan_order(&mut self, portfolio: &str, symbols: &[String]) -> Result<Plan<Reorder>> {
        let found = self.raw_portfolio(portfolio)?;
        let now = listed(&found);
        let wanted = plan::first(&now, symbols)?;
        let moves = wanted
            .iter()
            .enumerate()
            .map(|(n, s)| json!({"operation": "position_update", "posId": position(&found, s), "sortOrder": n}))
            .collect();
        Ok(self.plan(Reorder {
            portfolio: Some(portfolio.to_owned()),
            now,
            wanted,
            moves,
            kind: Value::Null,
        }))
    }

    pub fn apply_order(&mut self, plan: Plan<Reorder>) -> Result<()> {
        let order = self.take(plan)?;
        let id = order
            .portfolio
            .as_deref()
            .ok_or("this plan orders portfolios")?;
        self.operations(id, order.moves)?;
        if listed(&self.raw_portfolio(id)?) != order.wanted {
            return Err(Error::not_read_back("the order was not read back"));
        }
        Ok(())
    }

    /// The given portfolios first, in this order; the others keep theirs.
    pub fn plan_order_portfolios(&mut self, portfolios: &[String]) -> Result<Plan<Reorder>> {
        // Yahoo orders portfolios and watchlists as two separate lists.
        let first = portfolios.first().ok_or("no portfolio given")?;
        let kind = self.raw_portfolio(first)?["pfType"].clone();
        let now = ids_of_kind(&self.raw_portfolios()?, &kind);
        let wanted = plan::first(&now, portfolios)?;
        Ok(self.plan(Reorder {
            portfolio: None,
            now,
            wanted,
            moves: Vec::new(),
            kind,
        }))
    }

    pub fn apply_order_portfolios(&mut self, plan: Plan<Reorder>) -> Result<()> {
        let order = self.take(plan)?;
        if order.portfolio.is_some() {
            return Err("this plan orders symbols".into());
        }
        let user = self.client.user()?.to_owned();
        self.client.change(
            "PUT",
            &format!("/v6/finance/portfolio/reorder?action=reorder&userId={user}"),
            Some(&json!({"portfolioOrder": order.wanted.join(",")})),
        )?;
        if ids_of_kind(&self.raw_portfolios()?, &order.kind) != order.wanted {
            return Err(Error::not_read_back("the order was not read back"));
        }
        Ok(())
    }

    /// A new view, or with `id` a change of that one. Columns are separated by commas.
    pub fn plan_view(
        &mut self,
        name: &str,
        columns: &str,
        id: Option<&str>,
    ) -> Result<Plan<ViewWrite>> {
        let old = self.views()?;
        let before_ids = old.iter().map(|v| v.id.clone()).collect();
        let now = match id {
            Some(id) => Some(old.into_iter().find(|v| v.id == id).ok_or("no such view")?),
            None => None,
        };
        Ok(self.plan(ViewWrite {
            id: id.map(str::to_owned),
            name: name.to_owned(),
            columns: columns.to_owned(),
            now,
            before_ids,
        }))
    }

    /// Returns the view as read back.
    pub fn apply_view(&mut self, plan: Plan<ViewWrite>) -> Result<View> {
        let write = self.take(plan)?;
        let query = format!(
            "&viewId={}&viewName={}&columns={}&sortAscending=&sortColumns=",
            client::encoded(write.id.as_deref().unwrap_or("")),
            client::encoded(&write.name),
            client::encoded(&write.columns)
        );
        let method = if write.id.is_some() { "PUT" } else { "POST" };
        let matches = |v: &View| v.name == write.name && v.columns.join(",") == write.columns;
        let after = self.raw_views(method, &query)?;
        let mut found = after
            .iter()
            .filter(|row| row["viewId"].as_str().is_some())
            .map(View::new)
            .filter(|v| {
                matches(v)
                    && match &write.id {
                        Some(id) => &v.id == id,
                        None => !v.id.is_empty() && !write.before_ids.contains(&v.id),
                    }
            });
        match (found.next(), found.next()) {
            (Some(view), None) => Ok(view),
            _ => Err(Error::not_read_back("the intended view was not read back")),
        }
    }

    /// Only views made by hand can be deleted.
    pub fn plan_delete_view(&mut self, id: &str) -> Result<Plan<ViewRemoval>> {
        if !id.starts_with("view_") {
            return Err("only views made by hand can be deleted".into());
        }
        let view = self
            .views()?
            .into_iter()
            .find(|v| v.id == id)
            .ok_or("no such view")?;
        Ok(self.plan(ViewRemoval { view }))
    }

    pub fn apply_delete_view(&mut self, plan: Plan<ViewRemoval>) -> Result<()> {
        let removal = self.take(plan)?;
        let id = removal.view.id;
        let now = self.raw_views("DELETE", &format!("&viewId={}", client::encoded(&id)))?;
        if now.iter().any(|v| v["viewId"] == id.as_str()) {
            return Err(Error::not_read_back("the view is still there"));
        }
        Ok(())
    }
}

fn mode(cash_performance: bool) -> &'static str {
    if cash_performance { "AUTO" } else { "OFF" }
}
