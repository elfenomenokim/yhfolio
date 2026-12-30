//! Dated dividends from Yahoo chart events.
//! Chart amounts are per share after every later split. Yahoo restates the rows of a position that
//! was open at a split and leaves those of a position closed before it, so where a symbol has split
//! each row is first counted in today's shares, told apart by its price ([`returns::restate`]).
use crate::{Result, client, returns, settings};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct Dividend {
    /// Ex-dividend date as YYYYMMDD in the exchange timezone.
    pub ex_date: String,
    pub symbol: String,
    #[serde(serialize_with = "crate::plan::number")]
    pub shares: Decimal,
    /// Amount per share on the basis of today's share count.
    #[serde(serialize_with = "crate::plan::number")]
    pub per_share: Decimal,
    /// `shares * per_share`.
    #[serde(serialize_with = "crate::plan::number")]
    pub gross: Decimal,
}

/// Converts days since 1970-01-01 to (year, month, day) using Howard Hinnant's algorithm.
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (
        i32::try_from(year).unwrap_or_default(),
        u32::try_from(m).unwrap_or_default(),
        u32::try_from(d).unwrap_or_default(),
    )
}

/// Converts (year, month, day) to days since 1970-01-01.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Parses YYYYMMDD to Unix seconds at 00:00:00 UTC.
pub fn ymd_to_unix_utc(ymd: &str) -> Result<i64> {
    if !crate::plan::day(ymd) {
        return Err(format!("invalid date: {ymd}").into());
    }
    let y: i32 = ymd[0..4].parse()?;
    let m: u32 = ymd[4..6].parse()?;
    let d: u32 = ymd[6..8].parse()?;
    Ok(days_from_civil(y, m, d) * 86_400)
}

pub fn unix_to_ymd_utc(ts: i64) -> String {
    let days = ts.div_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}")
}

/// Day of week for days since 1970-01-01 where 0 = Sunday, 6 = Saturday.
fn sunday_dow(days: i64) -> i64 {
    (days + 4).rem_euclid(7)
}

/// UTC offset in seconds for `America/New_York` under post-2007 US DST rules.
fn ny_offset_secs(unix_ts: i64) -> i64 {
    let (y, _, _) = civil_from_days(unix_ts.div_euclid(86_400));
    let march1 = days_from_civil(y, 3, 1);
    let first_sun_mar = march1 + (7 - sunday_dow(march1)) % 7;
    let second_sun_mar = first_sun_mar + 7;
    let dst_start = second_sun_mar * 86_400 + 7 * 3600; // 02:00 EST = 07:00 UTC

    let nov1 = days_from_civil(y, 11, 1);
    let first_sun_nov = nov1 + (7 - sunday_dow(nov1)) % 7;
    let dst_end = first_sun_nov * 86_400 + 6 * 3600; // 02:00 EDT = 06:00 UTC

    if (dst_start..dst_end).contains(&unix_ts) {
        -4 * 3600
    } else {
        -5 * 3600
    }
}

/// Converts a Yahoo Unix timestamp to YYYYMMDD in the exchange's local timezone.
pub fn timestamp_to_exchange_ymd(ts: i64, tz_name: &str, fallback_gmt_offset: i64) -> String {
    let offset = match tz_name {
        "America/New_York" => ny_offset_secs(ts),
        "Asia/Seoul" | "Asia/Tokyo" => 9 * 3600,
        _ => fallback_gmt_offset,
    };
    unix_to_ymd_utc(ts + offset)
}

/// Parses Yahoo `/v8/finance/chart` response into dividends in date order.
pub fn parse_chart_dividends(doc: &Value) -> Result<Vec<(String, Decimal)>> {
    if let Some(reason) = doc["chart"]["error"]["description"].as_str() {
        return Err(reason.to_owned().into());
    }
    let result = doc["chart"]["result"]
        .get(0)
        .filter(|v| !v.is_null())
        .ok_or("chart answer has no result")?;
    let meta = &result["meta"];
    let tz_name = meta["exchangeTimezoneName"].as_str().unwrap_or("");
    let gmt_offset = meta["gmtoffset"].as_i64().unwrap_or(0);

    let mut events = Vec::new();
    if let Some(map) = result["events"]["dividends"].as_object() {
        for v in map.values() {
            let ts = v["date"].as_i64().ok_or("dividend missing date")?;
            let amount = settings::decimal(&v["amount"])?;
            let ex_date = timestamp_to_exchange_ymd(ts, tz_name, gmt_offset);
            events.push((ex_date, amount));
        }
    }

    events.sort_by(|a: &(String, Decimal), b| a.0.cmp(&b.0));
    Ok(events)
}

/// Shares of `symbol` held strictly before `ex_date` (YYYYMMDD).
pub fn shares_before(trades: &[Value], symbol: &str, ex_date: &str) -> Result<Decimal> {
    let mut total = Decimal::ZERO;
    for t in trades {
        if t["symbol"] != symbol {
            continue;
        }
        let date = t["date"].as_str().unwrap_or("");
        if date >= ex_date {
            continue;
        }
        let qty = settings::decimal(&t["quantity"])?;
        if t["type"] == "SELL" {
            total -= qty;
        } else {
            total += qty;
        }
    }
    Ok(total)
}

/// The rows of one symbol in today's shares, and what [`returns::restate`] left as recorded.
pub struct Holding {
    pub rows: Vec<Value>,
    pub restated: returns::Restated,
}

/// The rows of `symbol` with their share counts in today's shares, by [`returns::restate`].
/// The error names a row from before a split that cannot be told: no price, or no close that day.
pub fn in_todays_shares(
    trades: &[Value],
    symbol: &str,
    series: &returns::Series,
) -> Result<Holding> {
    let market = returns::Market::from([(symbol.to_owned(), series.clone())]);
    let mut rows: Vec<Value> = trades
        .iter()
        .filter(|t| t["symbol"] == symbol)
        .cloned()
        .collect();
    // The rows a split comes after, and where each stands in `rows`.
    let (mut before, mut places) = (Vec::new(), Vec::new());
    for (at, row) in rows.iter().enumerate() {
        let date = row["date"].as_str().unwrap_or("");
        let quantity = settings::decimal(&row["quantity"])?;
        let day = chrono::NaiveDate::parse_from_str(date, "%Y%m%d").ok();
        // With no split after it, a row counts the same whether or not Yahoo restated it.
        if quantity.is_zero() || day.is_some_and(|day| series.splits.iter().all(|s| s.0 <= day)) {
            continue;
        }
        // A spin-off adjustment alone changes no share count, so such a row needs no price.
        let needed = day.is_none_or(|day| {
            let mut later = series.splits.iter().filter(|s| s.0 > day);
            later.any(|s| returns::share_split(s.1))
        });
        // Which side the row is on does not change its basis.
        let trade = returns::Trade::new(
            Some(date),
            Some("BUY"),
            Some(symbol),
            quantity.to_f64(),
            row["pricePerShare"].as_f64(),
            None,
        );
        match trade {
            Ok(trade) if returns::on(&series.close, trade.date).is_some() => {
                before.push(trade);
                places.push(at);
            }
            _ if needed => {
                return Err(format!(
                    "the row of {date} is from before a split and needs a price and that day's close"
                )
                .into());
            }
            _ => {}
        }
    }
    let restated = returns::restate(&before, &market);
    for (&at, (trade, &factor)) in places.iter().zip(before.iter().zip(&restated.factors)) {
        if factor != 1.0 {
            let shares = Decimal::from_f64_retain(trade.quantity * factor)
                .ok_or("a restated share count is out of range")?;
            rows[at]["quantity"] =
                serde_json::from_str(&shares.round_dp(12).normalize().to_string())?;
        }
    }
    Ok(Holding { rows, restated })
}

/// The amount per share as paid then: the chart's figure has any spin-off adjustment taken out.
fn traded(
    restated: &returns::Restated,
    symbol: &str,
    ex_date: chrono::NaiveDate,
    per_share: Decimal,
) -> Decimal {
    let scale = restated.scale(symbol, ex_date);
    match Decimal::from_f64_retain(scale) {
        Some(scale) if scale != Decimal::ONE => (per_share * scale).round_dp(6).normalize(),
        _ => per_share,
    }
}

/// Determines the earliest date from which dividends are wanted per symbol.
///
/// When `since` is `Some(min_date)`, skips symbols that held zero shares on every date `>= min_date`
/// and starts at `min_date`. The chart is still asked from the first row, for the splits in between.
pub fn symbol_ranges(trades: &[Value], since: Option<&str>) -> Result<BTreeMap<String, String>> {
    let mut by_symbol: BTreeMap<String, Vec<(String, Decimal)>> = BTreeMap::new();
    for t in trades {
        let Some(symbol) = t["symbol"].as_str() else {
            continue;
        };
        let Some(date) = t["date"].as_str() else {
            continue;
        };
        if !crate::plan::day(date) {
            continue;
        }
        let qty = settings::decimal(&t["quantity"])?;
        let signed = if t["type"] == "SELL" { -qty } else { qty };
        by_symbol
            .entry(symbol.to_owned())
            .or_default()
            .push((date.to_owned(), signed));
    }

    let mut ranges = BTreeMap::new();
    for (symbol, mut entries) in by_symbol {
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        let Some(first_date) = entries.first().map(|e| e.0.clone()) else {
            continue;
        };
        match since {
            None => {
                ranges.insert(symbol, first_date);
            }
            Some(min_date) => {
                // Check if shares were ever positive on or after `min_date - 1` (i.e. held before any ex_date >= min_date).
                let mut balance = Decimal::ZERO;
                let mut had_before_min = false;
                let mut any_positive_at_or_after = false;
                let mut idx = 0;
                while idx < entries.len() && entries[idx].0.as_str() < min_date {
                    balance += entries[idx].1;
                    idx += 1;
                }
                if balance > Decimal::ZERO {
                    had_before_min = true;
                }
                while idx < entries.len() {
                    balance += entries[idx].1;
                    if balance > Decimal::ZERO {
                        any_positive_at_or_after = true;
                    }
                    idx += 1;
                }
                if had_before_min || any_positive_at_or_after {
                    let start = if first_date.as_str() > min_date {
                        first_date
                    } else {
                        min_date.to_owned()
                    };
                    ranges.insert(symbol, start);
                }
            }
        }
    }
    Ok(ranges)
}

pub(crate) struct Fetched {
    pub rows: Vec<Dividend>,
    pub warnings: Vec<String>,
    pub failed: BTreeSet<String>,
    pub currencies: BTreeMap<String, String>,
}

/// Dated dividends and the listing currencies from the same chart responses.
/// A refusal stops all remaining reads. Per-symbol failures are not treated as zero.
pub(crate) fn fetch(
    client: &client::Client,
    trades: &[Value],
    since: Option<&str>,
) -> Result<Fetched> {
    let ranges = symbol_ranges(trades, since)?;
    let mut starts = BTreeMap::new();
    for (symbol, start_ymd) in ranges {
        // A split after any row decides how that row counts, also one older than `since`.
        let first = trades
            .iter()
            .filter(|t| t["symbol"] == symbol.as_str())
            .filter_map(|t| t["date"].as_str())
            .filter(|date| crate::plan::day(date))
            .min()
            .unwrap_or(&start_ymd);
        starts.insert(symbol, ymd_to_unix_utc(first)? - 86_400);
    }
    let mut dividends = Vec::new();
    let mut warnings = Vec::new();
    let mut failed = BTreeSet::new();
    let mut currencies = BTreeMap::new();
    let charts = client.public_batch(starts.keys().cloned().collect(), |symbol| {
        client.history_chart_from(symbol, Some(starts[symbol]))
    })?;
    for (symbol, result) in charts {
        let doc = match result.and_then(|d| {
            if d.is_null() {
                Err("GET answered HTTP 404: no such symbol".into())
            } else {
                Ok(d)
            }
        }) {
            Ok(d) => d,
            Err(e) => {
                if e.ends_the_session() {
                    return Err(e);
                }
                warnings.push(format!("could not read dividends for {symbol}: {e}"));
                failed.insert(symbol);
                continue;
            }
        };
        if let Some(currency) = doc["chart"]["result"][0]["meta"]["currency"].as_str() {
            currencies.insert(symbol.clone(), currency.to_owned());
        }
        let events = match parse_chart_dividends(&doc) {
            Ok(e) => e,
            Err(e) => {
                warnings.push(format!("could not parse dividends for {symbol}: {e}"));
                failed.insert(symbol);
                continue;
            }
        };
        let split = doc["chart"]["result"][0]["events"]["splits"]
            .as_object()
            .is_some_and(|splits| !splits.is_empty());
        // The shared chart already contains the daily closes needed to tell a row's basis.
        let holding = if split {
            let holding = returns::Series::from_chart(&doc)
                .map_err(crate::Error::from)
                .and_then(|series| in_todays_shares(trades, &symbol, &series));
            match holding {
                Ok(holding) => Some(holding),
                Err(e) => {
                    if e.ends_the_session() {
                        return Err(e);
                    }
                    warnings.push(format!(
                        "could not count {symbol} shares across its split: {e}"
                    ));
                    failed.insert(symbol);
                    continue;
                }
            }
        } else {
            None
        };
        // The earliest ex-date listed, to tell whether a split left out matters to this list.
        let mut earliest = None;
        for (ex_date, per_share) in events {
            if since.is_some_and(|min| ex_date.as_str() < min) {
                continue;
            }
            let shares = match &holding {
                // Thirds and the like must add back up to whole shares.
                Some(holding) => shares_before(&holding.rows, &symbol, &ex_date)?
                    .round_dp(6)
                    .normalize(),
                None => shares_before(trades, &symbol, &ex_date)?,
            };
            if shares > Decimal::ZERO {
                let day = chrono::NaiveDate::parse_from_str(&ex_date, "%Y%m%d").ok();
                earliest = earliest.into_iter().chain(day).min();
                let per_share = match (&holding, day) {
                    (Some(holding), Some(day)) => {
                        traded(&holding.restated, &symbol, day, per_share)
                    }
                    _ => per_share,
                };
                dividends.push(Dividend {
                    ex_date,
                    symbol: symbol.clone(),
                    shares,
                    per_share,
                    gross: shares * per_share,
                });
            }
        }
        if let (Some(holding), Some(earliest)) = (&holding, earliest) {
            let kept: Vec<_> = holding.restated.kept.clone();
            if kept.iter().any(|(_, date, _)| earliest < *date) {
                warnings.extend(returns::kept_note(&kept));
            }
        }
    }

    dividends.sort_by(|a, b| (&a.ex_date, &a.symbol).cmp(&(&b.ex_date, &b.symbol)));
    Ok(Fetched {
        rows: dividends,
        warnings,
        failed,
        currencies,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::str::FromStr;

    fn dec(s: &str) -> Decimal {
        Decimal::from_str(s).unwrap()
    }

    #[test]
    fn civil_date_round_trip() {
        for (y, m, d, expected) in [
            (1970, 1, 1, 0),
            (2024, 2, 29, 19_782),
            (2026, 12, 8, 20_795),
            (2026, 12, 23, 20_810),
        ] {
            let days = days_from_civil(y, m, d);
            assert_eq!(days, expected);
            assert_eq!(civil_from_days(days), (y, m, d));
        }
    }

    #[test]
    fn ny_timezone_dst_handling() {
        // 2026-07-01 13:30:00Z = 09:30 EDT
        let july = days_from_civil(2026, 7, 1) * 86_400 + 13 * 3600 + 30 * 60;
        assert_eq!(
            timestamp_to_exchange_ymd(july, "America/New_York", -18_000),
            "20260701"
        );
        // 2026-12-23 04:00:00Z = 2026-12-22 23:00 EST
        let dec_early = days_from_civil(2026, 12, 23) * 86_400 + 4 * 3600;
        assert_eq!(
            timestamp_to_exchange_ymd(dec_early, "America/New_York", -18_000),
            "20261222"
        );
        // 2026-07-01 04:30:00Z = 2026-07-01 00:30 EDT (DST active) vs 2026-06-30 23:30 EST
        let july_early = days_from_civil(2026, 7, 1) * 86_400 + 4 * 3600 + 30 * 60;
        assert_eq!(
            timestamp_to_exchange_ymd(july_early, "America/New_York", -18_000),
            "20260701"
        );
    }

    #[test]
    fn chart_amounts_stay_on_the_present_share_basis() {
        let div_ts = ymd_to_unix_utc("20261125").unwrap() + 14 * 3600 + 30 * 60;
        let post_div_ts = ymd_to_unix_utc("20261215").unwrap() + 14 * 3600 + 30 * 60;
        let split_ts = ymd_to_unix_utc("20261208").unwrap() + 14 * 3600 + 30 * 60;

        let doc = json!({
            "chart": {
                "result": [{
                    "meta": {"exchangeTimezoneName": "America/New_York", "gmtoffset": -18000},
                    "events": {
                        "dividends": {
                            "1": {"date": div_ts, "amount": 4.0},
                            "2": {"date": post_div_ts, "amount": 0.5}
                        },
                        "splits": {
                            "1": {"date": split_ts, "numerator": 1, "denominator": 8, "splitRatio": "1:8"}
                        }
                    }
                }]
            }
        });
        let divs = parse_chart_dividends(&doc).unwrap();
        assert_eq!(
            divs,
            vec![
                ("20261125".into(), dec("4.0")),
                ("20261215".into(), dec("0.5")),
            ]
        );
    }

    #[test]
    fn shares_before_excludes_ex_date_trades() {
        let trades = vec![
            json!({"symbol": "FERN", "type": "BUY", "date": "20261220", "quantity": 100}),
            json!({"symbol": "FERN", "type": "BUY", "date": "20261223", "quantity": 50}),
            json!({"symbol": "FERN", "type": "SELL", "date": "20261223", "quantity": 25}),
            json!({"symbol": "BITU", "type": "BUY", "date": "20261221", "quantity": 10}),
        ];
        assert_eq!(
            shares_before(&trades, "FERN", "20261223").unwrap(),
            dec("100")
        );
        assert_eq!(
            shares_before(&trades, "FERN", "20261224").unwrap(),
            dec("125")
        );
        assert_eq!(
            shares_before(&trades, "BITU", "20261221").unwrap(),
            dec("0")
        );
    }

    /// Closes as the chart gives them: 100 throughout, in today's shares.
    fn split_series(splits: &[(&str, f64)]) -> returns::Series {
        let day = |text: &str| chrono::NaiveDate::parse_from_str(text, "%Y%m%d").unwrap();
        let mut date = day("20250101");
        let mut series = returns::Series::default();
        while date <= day("20251231") {
            series.close.insert(date, 100.0);
            date = date.succ_opt().unwrap();
        }
        series.splits = splits.iter().map(|(on, by)| (day(on), *by)).collect();
        series
    }

    fn row(symbol: &str, kind: &str, date: &str, quantity: u32, price: u32) -> Value {
        json!({"symbol": symbol, "type": kind, "date": date,
            "quantity": quantity, "pricePerShare": price})
    }

    fn held(trades: &[Value], symbol: &str, series: &returns::Series, date: &str) -> Decimal {
        let rows = in_todays_shares(trades, symbol, series).unwrap().rows;
        shares_before(&rows, symbol, date).unwrap()
    }

    #[test]
    fn open_rows_stay_and_closed_rows_are_counted_across_the_same_split() {
        let series = split_series(&[("20250602", 2.0)]);
        let trades = vec![
            // Open at the split: Yahoo has already made 10 at 200 into 20 at 100.
            row("FERN", "BUY", "20250102", 20, 100),
            // Sold before the split: still as traded.
            row("MOSS", "BUY", "20250102", 10, 200),
            row("MOSS", "SELL", "20250401", 10, 200),
        ];
        assert_eq!(held(&trades, "FERN", &series, "20250303"), dec("20"));
        assert_eq!(held(&trades, "FERN", &series, "20250901"), dec("20"));
        assert_eq!(held(&trades, "MOSS", &series, "20250303"), dec("20"));
        assert_eq!(held(&trades, "MOSS", &series, "20250901"), dec("0"));
    }

    #[test]
    fn rows_restated_for_the_first_of_two_splits_only() {
        let series = split_series(&[("20250602", 2.0), ("20251001", 3.0)]);
        // Bought as 10 at 600, open at the first split, sold before the second.
        let trades = vec![
            row("FERN", "BUY", "20250102", 20, 300),
            row("FERN", "SELL", "20250801", 20, 300),
        ];
        assert_eq!(held(&trades, "FERN", &series, "20250303"), dec("60"));
        assert_eq!(held(&trades, "FERN", &series, "20250701"), dec("60"));
        assert_eq!(held(&trades, "FERN", &series, "20251103"), dec("0"));
    }

    #[test]
    fn a_reverse_split_by_thirds_adds_back_to_nothing() {
        let series = split_series(&[("20250602", 1.0 / 3.0)]);
        let mut trades = vec![row("FERN", "BUY", "20250102", 30, 33)];
        trades.extend((0..3).map(|_| row("FERN", "SELL", "20250401", 10, 33)));
        let rows = in_todays_shares(&trades, "FERN", &series).unwrap().rows;
        let left = shares_before(&rows, "FERN", "20250901").unwrap();
        assert_eq!(left.round_dp(6), dec("0"));
    }

    #[test]
    fn a_row_from_before_a_split_without_a_price_is_refused() {
        let series = split_series(&[("20250602", 2.0)]);
        let mut unpriced = row("FERN", "BUY", "20250102", 10, 0);
        unpriced["pricePerShare"] = Value::Null;
        assert!(in_todays_shares(&[unpriced.clone()], "FERN", &series).is_err());
        // After the last split it needs none.
        unpriced["date"] = json!("20250701");
        assert_eq!(held(&[unpriced], "FERN", &series, "20250901"), dec("10"));
    }

    /// Review case: a restated open row beside a 1.05 split showed 18.9 shares and 18.90.
    #[test]
    fn a_ratio_near_one_leaves_the_recorded_shares() {
        let series = split_series(&[("20250602", 1.05)]);
        let trades = vec![row("FERN", "BUY", "20250102", 18, 103)];
        let holding = in_todays_shares(&trades, "FERN", &series).unwrap();
        assert_eq!(
            shares_before(&holding.rows, "FERN", "20250901").unwrap(),
            dec("18")
        );
        assert_eq!(holding.restated.kept.len(), 1);
    }

    #[test]
    fn a_spin_off_keeps_the_shares_and_the_dividend_paid_then() {
        let series = split_series(&[("20250602", 1.253)]);
        let trades = vec![json!({"symbol": "FERN", "type": "BUY", "date": "20250102",
            "quantity": 100, "pricePerShare": 125.3})];
        let holding = in_todays_shares(&trades, "FERN", &series).unwrap();
        assert_eq!(
            shares_before(&holding.rows, "FERN", "20250303").unwrap(),
            dec("100")
        );
        let day = |m| chrono::NaiveDate::from_ymd_opt(2025, m, 3).unwrap();
        let paid = |ex| traded(&holding.restated, "FERN", ex, dec("0.4"));
        assert_eq!(paid(day(3)), dec("0.5012"));
        assert_eq!(paid(day(9)), dec("0.4"));
    }

    #[test]
    fn symbol_ranges_skips_closed_before_since() {
        let trades = vec![
            json!({"symbol": "OLD", "type": "BUY", "date": "20250101", "quantity": 10}),
            json!({"symbol": "OLD", "type": "SELL", "date": "20250601", "quantity": 10}),
            json!({"symbol": "HELD", "type": "BUY", "date": "20250101", "quantity": 10}),
            json!({"symbol": "NEW", "type": "BUY", "date": "20261225", "quantity": 5}),
        ];
        let ranges = symbol_ranges(&trades, Some("20261223")).unwrap();
        assert!(!ranges.contains_key("OLD"));
        assert_eq!(ranges.get("HELD").map(String::as_str), Some("20261223"));
        assert_eq!(ranges.get("NEW").map(String::as_str), Some("20261225"));
    }

    #[test]
    fn chart_error_is_returned() {
        let doc = json!({
            "chart": {
                "result": null,
                "error": {"code": "Not Found", "description": "No data found, symbol may be delisted"}
            }
        });
        assert!(parse_chart_dividends(&doc).is_err());
    }
}
