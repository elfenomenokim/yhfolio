//! One profile's signed-in session and everything that only reads.
use crate::{
    Broker, Cash, CheckReport, Config, Dividend, Error, Paths, Portfolio, Result, Transaction,
    View, changes::same_portfolio, client, client::Client, dividends, plan, settings,
};
use rust_decimal::Decimal;
use serde::{Serialize, Serializer};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    ops::Deref,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// A change that has been read and worked out but not written. Only a [`Session`] makes one,
/// and applying it uses it up, so it cannot be written twice.
pub struct Plan<P> {
    pub(crate) profile: String,
    pub(crate) body: P,
}

impl<P> Deref for Plan<P> {
    type Target = P;
    fn deref(&self) -> &P {
        &self.body
    }
}

impl<P: Serialize> Serialize for Plan<P> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.body.serialize(s)
    }
}

/// Shared, read-back-based progress for trade and cash row changes. Auxiliary portfolio
/// writes are still tracked separately by `Session::track_writes` and `changes_sent`.
#[derive(Clone, Debug, Default)]
pub struct WriteProgress(Arc<AtomicU64>); // Attempted high, confirmed low: one coherent load.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WriteProgressSnapshot {
    pub attempted: u32,
    pub confirmed: u32,
}

impl WriteProgress {
    pub fn snapshot(&self) -> WriteProgressSnapshot {
        let packed = self.0.load(Ordering::SeqCst);
        WriteProgressSnapshot {
            attempted: (packed >> 32) as u32,
            confirmed: packed as u32,
        }
    }

    /// Reset between actions, never during an active write.
    pub fn reset(&self) {
        self.0.store(0, Ordering::SeqCst);
    }

    pub(crate) fn attempt(&self) {
        self.0.fetch_add(1 << 32, Ordering::SeqCst);
    }

    pub(crate) fn confirm(&self, count: usize) {
        self.0.fetch_add(count as u64, Ordering::SeqCst);
    }
}

/// An open session. It holds the lock that keeps requests one at a time across all runs, so
/// keep it no longer than needed and do not open a second one in the same process.
pub struct Session {
    pub(crate) client: Client,
    profile: String,
    pub(crate) paths: Paths,
    pub(crate) config: Config,
}

#[derive(Clone, Debug, Serialize)]
pub struct Holdings {
    pub portfolio: Portfolio,
    /// Shares per listed symbol, counted from the trades.
    pub holdings: Vec<Holding>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Holding {
    pub symbol: String,
    pub shares: f64,
}

/// Shares and cash as shown by Yahoo, without dividend or country-specific adjustments.
#[derive(Clone, Debug)]
pub struct Balance {
    pub portfolio: Portfolio,
    pub shares: BTreeMap<String, Decimal>,
    pub sold: Vec<String>,
    pub listed: Vec<String>,
    pub summed_from_trades: Vec<String>,
    pub cash: Option<Decimal>,
}

#[derive(Clone, Debug, Default)]
pub struct Quote {
    pub name: Option<String>,
    pub currency: Option<String>,
    /// YYYYMMDD at the exchange now, even if closed.
    pub exchange_today: Option<String>,
    /// The current session's date, or the last regular trade's date when closed.
    pub trade_date: Option<String>,
}

fn quote_from_chart(chart: &Value, now: i64) -> Option<Quote> {
    let found = &chart["result"][0];
    if !chart["error"].is_null() || !found.is_object() {
        return None;
    }
    let meta = &found["meta"];
    let name = ["longName", "shortName"]
        .into_iter()
        .find_map(|k| meta[k].as_str().filter(|s| !s.trim().is_empty()))
        .map(str::to_owned);
    let currency = meta["currency"]
        .as_str()
        .filter(|s| s.len() == 3 && s.bytes().all(|b| b.is_ascii_alphabetic()))
        .map(str::to_owned);
    let zone = meta["exchangeTimezoneName"]
        .as_str()
        .and_then(|s| s.parse::<chrono_tz::Tz>().ok());
    let local_day = |ts: i64| {
        let timestamp = chrono::DateTime::from_timestamp(ts, 0)?;
        // Use the offset at this instant, not today's offset for a prior trading day.
        let day = if let Some(zone) = zone {
            timestamp.with_timezone(&zone).format("%Y%m%d").to_string()
        } else {
            let offset = meta["gmtoffset"]
                .as_i64()
                .filter(|n| (-86_400..=86_400).contains(n))?;
            dividends::timestamp_to_exchange_ymd(ts, "", offset)
        };
        plan::day(&day).then_some(day)
    };
    let exchange_today = local_day(now);
    let active = match meta["marketState"].as_str() {
        Some(state) => matches!(state, "PRE" | "REGULAR" | "POST"),
        // Some charts give the exchange's actual session bounds instead of a state.
        None => ["pre", "regular", "post"].iter().any(|&key| {
            let period = &meta["currentTradingPeriod"][key];
            period["start"].as_i64().is_some_and(|start| start <= now)
                && period["end"].as_i64().is_some_and(|end| now < end)
        }),
    };
    let trade_date = if active {
        exchange_today.clone()
    } else {
        meta["regularMarketTime"]
            .as_i64()
            .filter(|ts| *ts <= now)
            .and_then(local_day)
    };
    Some(Quote {
        name,
        currency,
        exchange_today,
        trade_date,
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct Dividends {
    pub dividends: Vec<Dividend>,
    #[serde(serialize_with = "plan::number")]
    pub total_gross: Decimal,
    /// Symbols whose dividends could not be read; they are missing above.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

/// A portfolio held against a broker snapshot.
#[derive(Clone, Debug, Serialize)]
pub struct Check {
    pub portfolio: Portfolio,
    #[serde(serialize_with = "plan::number")]
    pub tax_rate: Decimal,
    pub tax_since: String,
    #[serde(flatten)]
    pub report: CheckReport,
    /// Dividends that could not be read.
    #[serde(skip)]
    pub warnings: Vec<String>,
}

impl Check {
    /// What applying would enter.
    pub fn entries(&self, adjust: bool) -> Vec<Cash> {
        let mut entries = self.report.tax_entries.clone();
        if adjust {
            entries.extend(self.report.adjust_entry.clone());
        }
        entries
    }
}

/// The portfolio answer carries its cash entries: deposits, withdrawals, fees and income.
pub(crate) fn cash_rows(portfolio: &Value) -> Result<Vec<Value>> {
    let cash = &portfolio["cashTransactions"];
    let rows = cash["transactions"].as_array().cloned().unwrap_or_default();
    if cash["totalCount"]
        .as_u64()
        .is_some_and(|n| n != rows.len() as u64)
    {
        return Err("Yahoo sent only part of the cash entries".into());
    }
    Ok(rows)
}

pub(crate) fn find(all: &[Value], id: &str) -> Result<Value> {
    Ok(all
        .iter()
        .find(|p| p["pfId"] == id)
        .cloned()
        .ok_or_else(|| format!("no portfolio {id}"))?)
}

impl Session {
    /// Opens the saved session of a profile. See [`crate::login`].
    pub fn open(paths: &Paths, config: &Config, profile: &str) -> Result<Self> {
        Self::open_at(paths, config, profile, None)
    }

    /// Like [`Session::open`], with a stub on 127.0.0.1 in place of Yahoo.
    pub fn open_at(
        paths: &Paths,
        config: &Config,
        profile: &str,
        stub: Option<&str>,
    ) -> Result<Self> {
        Ok(Self {
            client: Client::open(paths, profile, stub)?,
            profile: profile.to_owned(),
            paths: paths.clone(),
            config: config.clone(),
        })
    }

    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// How many changes were sent to Yahoo so far, answered or not.
    pub fn changes_sent(&self) -> u32 {
        self.client.changes_sent.load(Ordering::SeqCst)
    }

    /// Set the flag just before a write is handed to the network.
    pub fn track_writes(&mut self, flag: Arc<AtomicBool>) {
        self.client.write_started = Some(flag);
    }

    /// Share the ledger-row counters with a cancellation or output handler.
    pub fn track_progress(&mut self, progress: WriteProgress) {
        self.client.progress = progress;
    }

    pub fn write_progress(&self) -> WriteProgressSnapshot {
        self.client.progress.snapshot()
    }

    pub(crate) fn plan<P>(&self, body: P) -> Plan<P> {
        Plan {
            profile: self.profile.clone(),
            body,
        }
    }

    pub(crate) fn take<P>(&self, plan: Plan<P>) -> Result<P> {
        if plan.profile != self.profile {
            return Err(Error::Other(format!(
                "this plan was made for the profile {}",
                plan.profile
            )));
        }
        Ok(plan.body)
    }

    pub(crate) fn raw_portfolios(&mut self) -> Result<Vec<Value>> {
        self.client.portfolios()
    }

    pub(crate) fn raw_portfolio(&mut self, id: &str) -> Result<Value> {
        find(&self.raw_portfolios()?, id)
    }

    pub(crate) fn raw_transactions(&mut self, portfolio: &str) -> Result<Vec<Value>> {
        let value = self.client.get(&format!(
            "/ws/portfolio-api/v1/portfolio/transactions?pfId={}&category=trades&groupByPositionId=true&lang=en-US&region=US",
            client::encoded(portfolio)
        ))?;
        let mut all = Vec::new();
        // A portfolio without trades has no map or an empty one; any other shape is a change at Yahoo.
        let Some(map) = value["transactionsByPositionIdsMap"].as_object() else {
            return Err("Yahoo changed its transactions answer".into());
        };
        for part in map.values() {
            let rows = part["transactions"]
                .as_array()
                .ok_or("Yahoo changed its transactions answer")?;
            if part["totalCount"]
                .as_u64()
                .is_some_and(|n| n != rows.len() as u64)
            {
                return Err("Yahoo sent only part of the transactions".into());
            }
            all.extend(rows.iter().cloned());
        }
        Ok(all)
    }

    pub(crate) fn raw_cash(&mut self, portfolio: &str) -> Result<Vec<Value>> {
        cash_rows(&self.raw_portfolio(portfolio)?)
    }

    pub fn portfolios(&mut self) -> Result<Vec<Portfolio>> {
        Ok(self
            .raw_portfolios()?
            .into_iter()
            .map(Portfolio::new)
            .collect())
    }

    pub fn portfolio(&mut self, id: &str) -> Result<Portfolio> {
        Ok(Portfolio::new(self.raw_portfolio(id)?))
    }

    pub fn holdings(&mut self, id: &str) -> Result<Holdings> {
        let portfolio = self.portfolio(id)?;
        let rows = self.raw_transactions(id)?;
        let holdings = portfolio
            .positions
            .iter()
            .map(|p| Holding {
                symbol: p.symbol.clone(),
                shares: plan::shares(&rows, &p.symbol),
            })
            .collect();
        Ok(Holdings {
            portfolio,
            holdings,
        })
    }

    pub fn balance(&mut self, id: &str) -> Result<Balance> {
        let portfolio = self.portfolio(id)?;
        self.balance_from(portfolio, None)
    }

    pub(crate) fn balance_from(
        &mut self,
        portfolio: Portfolio,
        rows: Option<&[Value]>,
    ) -> Result<Balance> {
        let mut shares = BTreeMap::new();
        let mut sold = vec![];
        let mut listed = vec![];
        let mut summed_from_trades = vec![];
        let mut history = None;
        let fields = portfolio.raw["positions"].as_array().into_iter().flatten();
        for position in fields {
            let Some(symbol) = position["symbol"].as_str() else {
                continue;
            };
            match position["holdingsState"].as_str() {
                Some("CLOSED") => sold.push(symbol.to_owned()),
                Some("EMPTY") => listed.push(symbol.to_owned()),
                state => {
                    let quantity = (state == Some("OPEN"))
                        .then(|| settings::decimal(&position["quantity"]).ok())
                        .flatten();
                    let quantity = if let Some(quantity) = quantity {
                        quantity
                    } else {
                        if rows.is_none() && history.is_none() {
                            history = Some(self.raw_transactions(&portfolio.id)?);
                        }
                        let rows = rows.or(history.as_deref()).unwrap_or_default();
                        if !rows.iter().any(|row| row["symbol"] == symbol) {
                            listed.push(symbol.to_owned());
                            continue;
                        }
                        summed_from_trades.push(symbol.to_owned());
                        let total = plan::shares_decimal(rows, symbol)?;
                        if total.abs() <= Decimal::new(1, 13) {
                            Decimal::ZERO
                        } else {
                            total
                        }
                    };
                    if quantity.is_zero() {
                        sold.push(symbol.to_owned());
                    } else {
                        shares.insert(symbol.to_owned(), quantity);
                    }
                }
            }
        }
        sold.sort();
        listed.sort();
        let cash = settings::decimal(&portfolio.raw["cashPosition"]).ok();
        Ok(Balance {
            portfolio,
            shares,
            sold,
            listed,
            summed_from_trades,
            cash,
        })
    }

    /// Returns a fresh cached quote, without sending a request.
    pub fn cached_quote(&self, symbol: &str) -> Option<Quote> {
        quote_from_chart(
            &self.client.recent_chart(symbol)?["chart"],
            chrono::Utc::now().timestamp(),
        )
    }

    /// Confirms a ticker through the chart endpoint. Only an explicit not-found answer is a
    /// missing ticker; transport, refusal and unrecognized responses remain errors.
    pub fn quote(&self, symbol: &str) -> Result<Option<Quote>> {
        let now =
            i64::try_from(client::now_ms() / 1000).map_err(|_| "Clock value is out of range")?;
        let doc = match self.client.quote_chart(symbol, now) {
            Ok(doc) => doc,
            Err(Error::Other(message))
                if message.starts_with("GET answered HTTP 404:")
                    && (message.contains("no such symbol")
                        || message.contains("\"Not Found\"")
                        || message.contains("No data found, symbol may be delisted")) =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let chart = &doc["chart"];
        if chart["error"]["code"]
            .as_str()
            .is_some_and(|code| code.eq_ignore_ascii_case("Not Found"))
        {
            return Ok(None);
        }
        quote_from_chart(chart, now)
            .map(Some)
            .ok_or_else(|| "Yahoo did not return a usable quote".into())
    }

    /// Search hints only: a caller must ask the person to choose and verify the ticker.
    /// Returns at most five distinct (symbol, name and exchange) pairs.
    pub fn search_symbols(&self, text: &str) -> Result<Vec<(String, String)>> {
        let reply = self.client.get(&format!(
            "/v1/finance/search?q={}&quotesCount=6&newsCount=0",
            client::encoded(text)
        ))?;
        let mut hits = Vec::new();
        for quote in reply["quotes"].as_array().into_iter().flatten() {
            let Some(symbol) = quote["symbol"].as_str() else {
                continue;
            };
            if symbol.is_empty()
                || symbol.chars().any(|c| c.is_whitespace() || c.is_control())
                || matches!(
                    quote["quoteType"].as_str(),
                    Some("OPTION" | "CRYPTOCURRENCY")
                )
                || hits.iter().any(|(s, _)| s == symbol)
            {
                continue;
            }
            let name = ["shortname", "longname"]
                .into_iter()
                .find_map(|key| quote[key].as_str().filter(|s| !s.is_empty()));
            let label = name
                .into_iter()
                .chain(quote["exchDisp"].as_str())
                .collect::<Vec<_>>()
                .join(" · ");
            hits.push((symbol.to_owned(), label));
            if hits.len() == 5 {
                break;
            }
        }
        Ok(hits)
    }

    /// The trades of a portfolio, in Yahoo's order.
    pub fn transactions(&mut self, id: &str) -> Result<Vec<Transaction>> {
        Ok(self
            .raw_transactions(id)?
            .into_iter()
            .map(Transaction::new)
            .collect())
    }

    /// Deposits, withdrawals, fees and income.
    pub fn cash_entries(&mut self, id: &str) -> Result<Vec<Transaction>> {
        Ok(self
            .raw_cash(id)?
            .into_iter()
            .map(Transaction::new)
            .collect())
    }

    pub fn dividends(&mut self, id: &str) -> Result<Dividends> {
        self.raw_portfolio(id)?;
        let trades = self.raw_transactions(id)?;
        let fetched = dividends::fetch(&self.client, &trades, None)?;
        Ok(Dividends {
            total_gross: fetched.rows.iter().map(|d| d.gross).sum(),
            dividends: fetched.rows,
            warnings: fetched.warnings,
        })
    }

    /// Every portfolio as Yahoo answers it, with its cash entries and, added, its trades.
    pub fn export(&mut self) -> Result<Vec<Value>> {
        let mut all = self.raw_portfolios()?;
        for p in &mut all {
            let held = p["positions"].as_array().is_some_and(|x| !x.is_empty());
            let id = p["pfId"].as_str().unwrap_or("").to_owned();
            if held && id.starts_with("p_") {
                p["trades"] = self.raw_transactions(&id)?.into();
            }
        }
        Ok(all)
    }

    pub(crate) fn raw_views(&mut self, method: &str, query: &str) -> Result<Vec<Value>> {
        self.raw_portfolios()?;
        let user = self.client.user()?.to_owned();
        let path = format!("/v6/finance/portfolio/view?formatted=true&userId={user}");
        if method != "GET" {
            self.client
                .change(method, &format!("{path}{query}"), None)?;
        }
        self.client.get(&path)?["finance"]["result"]
            .as_array()
            .cloned()
            .ok_or_else(|| "Yahoo changed its view answer".into())
    }

    pub fn views(&mut self) -> Result<Vec<View>> {
        Ok(self.raw_views("GET", "")?.iter().map(View::new).collect())
    }

    /// Holds a portfolio against a broker snapshot. Reads only; see [`Session::apply_check`].
    pub fn check(&mut self, portfolio: &str, broker: &Broker) -> Result<Plan<Check>> {
        let account = settings::load(&self.paths, &self.profile, portfolio)?
            .ok_or_else(|| format!("no settings for {}/{portfolio}", self.profile))?;
        let tax_rate = account
            .dividend_tax_rate
            .ok_or("settings missing dividend_tax_rate")?;
        let tax_since = account
            .dividend_tax_since
            .ok_or("settings missing dividend_tax_since")?;
        let found = self.raw_portfolio(portfolio)?;
        let currency = found["cashCurrency"].as_str().or_else(|| found["baseCurrency"].as_str())
            .ok_or("Yahoo did not give a cash currency. Use the basic comparison without tax adjustments.")?.to_owned();
        let yahoo_cash = settings::decimal(&found["cashPosition"]).map_err(
            |_| "Yahoo does not show a cash balance here. Use basic comparison to check shares.",
        )?;
        let trades = self.raw_transactions(portfolio)?;
        let cash_before = cash_rows(&found)?;
        let min_since = broker
            .unpaid
            .iter()
            .map(|u| u.ex_date.as_str())
            .min()
            .map_or(tax_since.as_str(), |u| u.min(&tax_since));
        let fetched = dividends::fetch(&self.client, &trades, Some(min_since))?;
        let today = dividends::unix_to_ymd_utc((client::now_ms() / 1000) as i64);
        let report = plan::check_portfolio(
            &self.config.notes,
            yahoo_cash,
            broker,
            &trades,
            &cash_before,
            &fetched.rows,
            tax_rate,
            &tax_since,
            &currency,
            &today,
            &fetched.failed,
        )?;
        Ok(self.plan(Check {
            portfolio: Portfolio::new(found),
            tax_rate,
            tax_since,
            report,
            warnings: fetched.warnings,
        }))
    }

    /// Enters the missing dividend taxes and, with `adjust`, the remaining cash difference.
    /// Returns the rows that were read back.
    pub fn apply_check(&mut self, plan: Plan<Check>, adjust: bool) -> Result<Vec<Cash>> {
        let check = self.take(plan)?;
        if adjust && (!check.warnings.is_empty() || !check.report.unpaid_warnings.is_empty()) {
            return Err(
                "refusing --adjust --apply because some dividends could not be read or matched"
                    .into(),
            );
        }
        let entries = check.entries(adjust);
        if entries.is_empty() {
            return Ok(entries);
        }
        let id = check.portfolio.id.as_str();
        self.client.prepare_change()?;
        let current = self.raw_portfolio(id)?;
        if !same_portfolio(&check.portfolio.raw, &current)? {
            return Err(
                "The portfolio changed since the preview. Nothing was written; review it again."
                    .into(),
            );
        }
        self.add_cash_batch(id, cash_rows(&current)?, entries)
    }

    /// Writes one operation of Yahoo's portfolio update.
    pub(crate) fn operations(&mut self, portfolio: &str, operations: Vec<Value>) -> Result<bool> {
        let user = self.client.user()?.to_owned();
        let body = json!({"operations": operations,
            "parameters": {"fullResponse": true, "pfId": portfolio, "userId": user, "userIdType": "guid"}});
        let path = format!(
            "/v6/finance/portfolio/update?action=update&formatted=true&pfId={}&userId={user}",
            client::encoded(portfolio)
        );
        self.client.change("PUT", &path, Some(&body))
    }

    /// Dates from each of `dates` on where cash, counted with dividends, is below zero.
    pub(crate) fn negative_cash(
        &mut self,
        portfolio: &Value,
        trades: &[Value],
        cash: &[Value],
        dates: &[String],
    ) -> Result<Vec<String>> {
        if dates.is_empty() {
            return Ok(Vec::new());
        }
        let dividends::Fetched {
            rows: divs,
            mut warnings,
            currencies,
            ..
        } = dividends::fetch(&self.client, trades, None)?;
        // Use listing units from the same chart read. An incomplete or mixed series
        // cannot prove an overdraft, since Yahoo converts trades at historical rates.
        let currency = portfolio["cashCurrency"]
            .as_str()
            .or_else(|| portfolio["baseCurrency"].as_str());
        if currency.is_none()
            || cash.iter().any(|c| c["currency"].as_str() != currency)
            || trades.iter().any(|t| {
                let symbol = t["symbol"].as_str().unwrap_or("");
                currencies.get(symbol).map(String::as_str) != currency
            })
        {
            warnings.push("Skipped the daily cash check: currencies differ or are unknown. Yahoo converts trades for automatic cash balances.".to_owned());
            return Ok(warnings);
        }
        let series = plan::dated_cash_series(trades, cash, &divs)?;
        for date in dates {
            let neg = plan::negative_dates_from(&series, date);
            if !neg.is_empty() {
                let (first_d, first_b) = &neg[0];
                let (low_d, low_b) = neg.iter().min_by_key(|(_, b)| *b).unwrap_or(&neg[0]);
                warnings.push(format!(
                    "dated cash falls below zero on {} date(s) from {date} on (first: {first_d} {:.2}, lowest: {low_d} {:.2})",
                    neg.len(),
                    plan::round_money(*first_b),
                    plan::round_money(*low_b),
                ));
            }
        }
        Ok(warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trade_dates_follow_the_exchange_clock_and_last_session() {
        let ts = |stamp: &str| {
            chrono::DateTime::parse_from_rfc3339(stamp)
                .unwrap()
                .timestamp()
        };
        let ny = "America/New_York";
        // Fixed wall clocks at the trader, not the machine running the test.
        for (clock, zone, state, last, expected) in [
            ("2026-12-30T00:02:00+09:00", ny, "REGULAR", None, "20261229"),
            (
                "2026-12-30T10:30:00+09:00",
                ny,
                "CLOSED",
                Some("2026-12-29T16:00:00-05:00"),
                "20261229",
            ),
            (
                "2026-12-20T18:00:00+09:00",
                ny,
                "CLOSED",
                Some("2026-12-18T16:00:00-05:00"),
                "20261218",
            ),
            (
                "2026-12-28T20:30:00-05:00",
                "Asia/Seoul",
                "REGULAR",
                None,
                "20261229",
            ),
            (
                "2026-07-07T04:30:00Z",
                ny,
                "CLOSED",
                Some("2026-07-07T04:15:00Z"),
                "20260707",
            ),
            (
                "2026-12-29T04:30:00Z",
                ny,
                "CLOSED",
                Some("2026-12-29T04:15:00Z"),
                "20261228",
            ),
            (
                "2026-07-06T18:30:00+09:00",
                ny,
                "PRE",
                Some("2026-07-02T16:00:00-04:00"),
                "20260706",
            ),
            ("2026-07-07T08:30:00+09:00", ny, "POST", None, "20260706"),
        ] {
            let meta = json!({"marketState":state, "exchangeTimezoneName":zone,
                "regularMarketTime":last.map(ts), "gmtoffset":-18000});
            let quote = quote_from_chart(&json!({"result":[{"meta":meta}]}), ts(clock)).unwrap();
            assert_eq!(quote.trade_date.as_deref(), Some(expected), "{clock}");
        }
        // London is already on the next calendar day during British Summer Time.
        let chart = json!({"result":[{"meta":{"exchangeTimezoneName":"Europe/London",
            "marketState":"CLOSED","regularMarketTime":ts("2026-07-06T23:30:00Z")}}]});
        assert_eq!(
            quote_from_chart(&chart, ts("2026-07-07T05:05:00Z"))
                .unwrap()
                .trade_date
                .as_deref(),
            Some("20260707")
        );
        let now = ts("2026-12-29T15:02:00Z");
        let chart = json!({"result":[{"meta":{"exchangeTimezoneName":ny,
            "currentTradingPeriod":{"regular":{"start":now-120,"end":now+120}}}}]});
        assert_eq!(
            quote_from_chart(&chart, now).unwrap().trade_date.as_deref(),
            Some("20261229")
        );
        assert!(
            quote_from_chart(&chart, now + 121)
                .unwrap()
                .trade_date
                .is_none()
        );
    }
}
