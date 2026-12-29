//! Dated dividends from Yahoo chart events.
//! Chart amounts are per share after every later split, and Yahoo keeps the share counts of a
//! portfolio on that same basis, so the two are multiplied as they are.
use crate::{Result, client, settings};
use rust_decimal::Decimal;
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

/// Determines the earliest date from which to request chart events per symbol.
///
/// When `since` is `Some(min_date)`, skips symbols that held zero shares on every date `>= min_date`
/// and starts the chart window at `min_date` (buffered back 1 day when fetching).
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

/// Fetches dated dividends for a portfolio from Yahoo chart API.
///
/// Returns `(dividends, warnings, failed_symbols)`.
/// Fatal session/rate-limit errors stop immediately and are returned as `Err`.
/// Per-symbol failures are recorded in `warnings` and `failed_symbols` without treating them as zero.
pub fn fetch(
    client: &client::Client,
    trades: &[Value],
    since: Option<&str>,
) -> Result<(Vec<Dividend>, Vec<String>, BTreeSet<String>)> {
    let ranges = symbol_ranges(trades, since)?;
    let now_s =
        i64::try_from(client::now_ms() / 1000).map_err(|_| "Clock value is out of range")?;
    let period2 = now_s + 2 * 86_400;

    let mut dividends = Vec::new();
    let mut warnings = Vec::new();
    let mut failed = BTreeSet::new();

    for (symbol, start_ymd) in ranges {
        let period1 = ymd_to_unix_utc(&start_ymd)? - 86_400;
        let doc = match client.chart(&symbol, period1, period2) {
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
        let events = match parse_chart_dividends(&doc) {
            Ok(e) => e,
            Err(e) => {
                warnings.push(format!("could not parse dividends for {symbol}: {e}"));
                failed.insert(symbol);
                continue;
            }
        };
        for (ex_date, per_share) in events {
            if since.is_some_and(|min| ex_date.as_str() < min) {
                continue;
            }
            let shares = shares_before(trades, &symbol, &ex_date)?;
            if shares > Decimal::ZERO {
                dividends.push(Dividend {
                    ex_date,
                    symbol: symbol.clone(),
                    shares,
                    per_share,
                    gross: shares * per_share,
                });
            }
        }
    }

    dividends.sort_by(|a, b| (&a.ex_date, &a.symbol).cmp(&(&b.ex_date, &b.symbol)));
    Ok((dividends, warnings, failed))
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
