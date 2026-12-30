//! Invented Yahoo charts and portfolios for the read-only allocation commands.
use chrono::{Datelike, Days, Utc, Weekday};
use serde_json::{Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
pub struct Data {
    pub portfolios: Vec<Value>,
    pub charts: BTreeMap<String, Value>,
    pub lookup: BTreeMap<String, Value>,
}

pub fn portfolio(id: &str, currency: &str, cash: f64, holdings: &[(&str, f64)]) -> Value {
    let positions: Vec<_> = holdings
        .iter()
        .map(|(symbol, shares)| json!({"symbol":symbol,"holdingsState":"OPEN","quantity":shares}))
        .collect();
    json!({"pfId":id,"pfName":format!("Sample {id}"),"pfType":"MANUAL_PORTFOLIO","baseCurrency":currency,"cashPosition":cash,"positions":positions})
}

/// Raw closes are deliberately constant. A nonzero beta must be from adjusted closes.
pub fn chart(symbol: &str, quote: f64, slope: f64, days: usize) -> Value {
    let end = Utc::now().date_naive();
    let korea = symbol.ends_with(".KS") || symbol == "^KS11";
    let (currency, tz) = if korea {
        ("KRW", "Asia/Seoul")
    } else {
        ("USD", "America/New_York")
    };
    let last = (end - Days::new(1))
        .and_hms_opt(14, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp();
    let mut timestamps = Vec::new();
    let mut closes = Vec::new();
    let mut adjusted = Vec::new();
    let mut price = 100.0;
    for shift in (1..=days).rev() {
        let date = end - Days::new(shift.try_into().unwrap());
        if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            continue;
        }
        let oscillation = ((date.num_days_from_ce() * 13) % 29) - 14;
        price *= 1.0 + f64::from(oscillation) * 0.001 * slope;
        timestamps.push(date.and_hms_opt(14, 0, 0).unwrap().and_utc().timestamp());
        closes.push(quote);
        adjusted.push(price);
    }
    json!({"chart":{"error":null,"result":[{
        "meta":{"symbol":symbol,"longName":format!("{symbol} Example"),"instrumentType":"EQUITY",
            "currency":currency,"exchangeTimezoneName":tz,"regularMarketTime":last,"regularMarketPrice":quote},
        "timestamp":timestamps,"indicators":{"quote":[{"close":closes}],"adjclose":[{"adjclose":adjusted}]}
    }]}})
}

pub fn fund(chart: &mut Value, name: &str, category: Option<&str>) {
    let meta = &mut chart["chart"]["result"][0]["meta"];
    meta["instrumentType"] = json!("ETF");
    meta["longName"] = json!(name);
    if let Some(category) = category {
        meta["category"] = json!(category);
    }
}

pub fn plain() -> Data {
    Data {
        portfolios: vec![portfolio("p_41", "USD", 100.0, &[("FERN", 10.0)])],
        charts: BTreeMap::from([
            ("FERN".into(), chart("FERN", 20.0, 1.25, 1900)),
            ("^GSPC".into(), chart("^GSPC", 100.0, 1.0, 1900)),
        ]),
        ..Data::default()
    }
}

pub fn fund_questions(fund_slope: f64) -> Data {
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        100.0,
        &[("XPHO", 2.0), ("TWIG", 2.0)],
    )];
    let mut fund_chart = chart("XPHO", 100.0, fund_slope, 390);
    fund(
        &mut fund_chart,
        "Example Daily Semiconductors Top 5 Bull 2X ETF",
        None,
    );
    data.charts.extend([
        ("XPHO".into(), fund_chart),
        ("SOXX".into(), chart("SOXX", 20.0, 1.6, 1900)),
        ("TWIG".into(), chart("TWIG", 20.0, 0.4, 95)),
    ]);
    data
}

pub fn count_charts(s: &super::Stub) -> usize {
    s.log()
        .iter()
        .filter(|line| line.starts_with("GET /v8/finance/chart/"))
        .count()
}

/// Simulates elapsed cache time without waiting for the quote TTL in tests.
pub fn age_chart(home: &super::Home, kind: &str, symbol: &str, age_ms: u64) {
    let key: String = symbol.bytes().map(|b| format!("{b:02x}")).collect();
    let path = home.path().join(format!(
        ".local/state/yhfolio/market-charts/{kind}-{key}.json"
    ));
    let mut entry: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let at = entry["at_ms"].as_u64().unwrap();
    entry["at_ms"] = json!(at - age_ms);
    std::fs::write(path, entry.to_string()).unwrap();
}
