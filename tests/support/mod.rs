//! A local stand-in for Yahoo's portfolio interface, with made-up data. Tests never reach Yahoo.
#![allow(dead_code)]
pub mod cases;
pub mod market;

use rust_decimal::Decimal;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// What the made-up cookie of the saved test session holds; no output may ever contain it.
pub const SECRET: &str = "s3cr3t-cookie-value";

#[derive(Clone, Default)]
pub struct Faults {
    /// Start as a new account, with no portfolios or transactions.
    pub empty: bool,
    pub mixed: bool,
    pub counted_lots: bool,
    pub shift_before_write: bool,
    pub delay_write_reply: bool,
    /// Delay public rate-limit responses so all four slots receive the same refusal burst.
    pub delay_refusal_reply: bool,
    /// Answer every request with this status.
    pub status: Option<u16>,
    /// Dividend answers for this symbol fail.
    pub bad_chart: Option<&'static str>,
    /// Changes are answered as accepted but nothing is stored.
    pub ignore_changes: bool,
    /// Move says it succeeded but the position still appears at the source.
    pub ignore_position_move: bool,
    /// Changes get no answer at all.
    pub drop_changes: bool,
}

#[derive(Clone)]
struct State {
    portfolios: Vec<Value>,
    trades: Vec<(String, Value)>,
    views: Vec<Value>,
    faults: Faults,
    log: Vec<String>,
    serial: u32,
    trade_reads: u32,
    market: Option<market::Data>,
}

pub struct Stub {
    pub url: String,
    state: Arc<Mutex<State>>,
}

fn day(ymd: (i64, i64, i64)) -> i64 {
    // 15:00 UTC, the same New York day.
    let (y, m, d) = ymd;
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146_097 + doe - 719_468) * 86_400 + 15 * 3600
}

fn cash_row(id: &str, kind: &str, date: &str, quantity: f64, currency: &str, note: &str) -> Value {
    json!({"id": id, "positionId": "cash", "type": kind, "date": date, "quantity": quantity,
        "currency": currency, "comment": note})
}

fn portfolios() -> Vec<Value> {
    vec![
        // 297.05 deposit - 3.08 fees - 246.28 net trades + 15.06 dividends = 62.75 USD.
        json!({"pfId": "p_41", "pfName": "Orchard", "pfType": "MANUAL_PORTFOLIO", "baseCurrency": "USD",
            "cashPosition": null, "cashPerformanceSettings": {"mode": "AUTO"}, "includeInTotalCalculation": true,
            "positions": [
                {"posId": "pos_2", "symbol": "MOSS", "sortOrder": 1},
                {"posId": "pos_1", "symbol": "FERN", "sortOrder": 0},
                {"posId": "pos_3", "symbol": "OLD", "sortOrder": 2}],
            "cashTransactions": {"totalCount": 3, "transactions": [
                cash_row("c1", "DEPOSIT", "20250101", 297.05, "USD", ""),
                cash_row("c2", "FEE", "20260601", 2.0, "USD", "a note"),
                cash_row("c3", "FEE", "20260923", 1.08, "USD", "원천징수 FERN 20260923")]}}),
        json!({"pfId": "p_57", "pfName": "Empty", "pfType": "MANUAL_PORTFOLIO", "baseCurrency": "KRW",
            "cashPosition": null, "cashPerformanceSettings": {"mode": "OFF"}, "includeInTotalCalculation": true,
            "positions": []}),
        json!({"pfId": "p_68", "pfName": "TEST practice", "pfType": "MANUAL_PORTFOLIO", "baseCurrency": "USD",
            "cashPosition": null, "cashPerformanceSettings": {"mode": "OFF"}, "includeInTotalCalculation": false,
            "positions": [], "cashTransactions": {"totalCount": 1, "transactions": [
                cash_row("practice_seed", "DEPOSIT", "20250101", 0.0, "USD", "")]}}),
    ]
}

fn trades() -> Vec<(String, Value)> {
    let row = |id: &str,
               position: &str,
               symbol: &str,
               kind: &str,
               date: &str,
               quantity: f64,
               price: f64| {
        json!({"id": id, "positionId": position, "symbol": symbol, "type": kind, "date": date,
            "quantity": quantity, "pricePerShare": price, "comment": ""})
    };
    let mut first = row("t1", "pos_1", "FERN", "BUY", "20260102", 18.0, 8.5);
    first["commission"] = json!(0.03);
    vec![
        ("p_41".into(), first),
        (
            "p_41".into(),
            row("t2", "pos_1", "FERN", "BUY", "20261201", 7.0, 9.75),
        ),
        (
            "p_41".into(),
            row("t3", "pos_2", "MOSS", "BUY", "20260105", 6.0, 12.5),
        ),
        (
            "p_41".into(),
            row("t4", "pos_3", "OLD", "BUY", "20250102", 10.0, 20.0),
        ),
        (
            "p_41".into(),
            row("t5", "pos_3", "OLD", "SELL", "20250602", 10.0, 25.0),
        ),
    ]
}

fn mixed(portfolios: &mut Vec<Value>, trades: &mut Vec<(String, Value)>) {
    let watch: Vec<_> = ["^IXIC", "NG=F", "EURJPY=X", "LTC-USD", "^TNX"]
        .into_iter()
        .map(|symbol| json!({"symbol":symbol,"holdingsState":"EMPTY"}))
        .collect();
    portfolios.insert(0, json!({"pfId":"p_79","pfName":"Market notes","pfType":"WATCHLIST","baseCurrency":"USD","positions":watch}));
    portfolios.push(json!({"pfId":"mfap_illustration_long_id_abc123","pfName":"No cash example","pfType":"MANUAL_PORTFOLIO","baseCurrency":"USD",
        "positions":[{"posId":"custom_1","symbol":"USD=X","holdingsState":"OPEN","quantity":0.47}]}));
    portfolios.push(
        json!({"pfId":"p_93","pfName":"Automated example","pfType":"UNKNOWN_SAMPLE_TYPE",
        "positions":[{"symbol":"GC=F","holdingsState":"EMPTY"}]}),
    );
    let pf = portfolios.iter_mut().find(|p| p["pfId"] == "p_57").unwrap();
    pf["cashCurrency"] = json!("KRW");
    pf["cashTransactions"] = json!({"totalCount": 1, "transactions": [
        cash_row("mixed_seed", "DEPOSIT", "20250101", 43000.0, "KRW", "")]});
    let pf = portfolios.iter_mut().find(|p| p["pfId"] == "p_41").unwrap();
    pf["positions"][0]["holdingsState"] = json!("OPEN");
    pf["positions"][0]["quantity"] = json!(6);
    pf["positions"][1]["holdingsState"] = json!("OPEN");
    pf["positions"][1]["quantity"] = json!(50);
    pf["positions"][2]["holdingsState"] = json!("CLOSED");
    trades.push(("mfap_illustration_long_id_abc123".into(),
        json!({"id":"example-long-trade-6182","positionId":"custom_1","symbol":"USD=X","type":"BUY","date":"20261218","quantity":0.47,"pricePerShare":1})));
    let positions: Vec<_> = (1..=50)
        .map(|i| {
            json!({
                "posId":format!("big_{i}"), "symbol":format!("SAMPLE{i}"),
                "holdingsState":if i == 50 {"OPEN"} else {"CLOSED"},
            })
        })
        .collect();
    for i in 1..=50 {
        for j in 0..8 {
            trades.push(("p_46".into(), json!({"id":format!("sample_{i}_{j}"),"positionId":format!("big_{i}"),"symbol":format!("SAMPLE{i}"),"type":if j % 2 == 0 {"BUY"} else {"SELL"},"date":"20261212","quantity":2,"pricePerShare":10})));
        }
    }
    let mut positions = positions;
    positions[49]["quantity"] = json!(0.47);
    portfolios.push(
        json!({"pfId":"p_46","pfName":"Large example","pfType":"MANUAL_PORTFOLIO",
        "baseCurrency":"EUR","cashPosition":null,"positions":positions,
        "cashTransactions":{"totalCount":1,"transactions":[
            cash_row("large_seed", "DEPOSIT", "20250101", 0.0, "EUR", "")]}}),
    );
}

fn chart(symbol: &str) -> Value {
    let name = match symbol {
        "FERN" => Some("Fern Example"),
        "AAPL" => Some("Apple Inc."),
        "VOD.L" => Some("Vodafone Group"),
        "005930.KS" => Some("Samsung Electronics"),
        "247540.KQ" => Some("EcoPro BM"),
        _ => None,
    };
    let currency = if symbol.ends_with(".KS") || symbol.ends_with(".KQ") {
        "KRW"
    } else if symbol.ends_with(".L") {
        "GBp"
    } else {
        "USD"
    };
    let dividends = match symbol {
        "FERN" => json!({
            "a": {"date": day((2026, 9, 23)), "amount": 0.4},
            "b": {"date": day((2026, 12, 23)), "amount": 0.24}}),
        "MOSS" => json!({"a": {"date": day((2026, 12, 1)), "amount": 0.31}}),
        "CASHCASE" => json!({"a": {"date": day((2026, 12, 23)), "amount": 0.195}}),
        _ => json!({}),
    };
    let (zone, offset) = match currency {
        "KRW" => ("Asia/Seoul", 32400),
        "GBp" => ("Europe/London", 0),
        _ => ("America/New_York", -18000),
    };
    let mut meta = json!({"symbol":symbol, "shortName":name, "currency":currency,
        "exchangeTimezoneName":zone, "gmtoffset":offset});
    if symbol == "TQQQ" {
        meta["marketState"] = json!("CLOSED");
        meta["regularMarketTime"] = json!(day((2026, 12, 18)));
    }
    json!({"chart": {"error": null, "result": [{
        "meta": meta,
        "events": {"dividends": dividends}}]}})
}

fn amount(row: &Value, field: &str) -> Decimal {
    let value = &row[field];
    if value.is_null() {
        return Decimal::ZERO;
    }
    value.to_string().parse().unwrap()
}

fn cash_position(portfolio: &Value, trades: &[(String, Value)]) -> Value {
    let Some(rows) = portfolio["cashTransactions"]["transactions"]
        .as_array()
        .filter(|rows| !rows.is_empty())
    else {
        // OFF was measured without cash rows. Assume AUTO also stays null until a cash row exists.
        return Value::Null;
    };
    let mut balance: Decimal = rows
        .iter()
        .map(|row| match row["type"].as_str() {
            Some("DEPOSIT" | "INCOME") => amount(row, "quantity"),
            Some("WITHDRAWAL" | "FEE") => -amount(row, "quantity"),
            _ => Decimal::ZERO,
        })
        .sum();

    // Assume switching back to OFF restores cash rows only; that direction was not measured.
    if portfolio["cashPerformanceSettings"]["mode"] == "AUTO" {
        let mut lots = BTreeMap::<&str, Vec<(&str, Decimal)>>::new();
        for (_, row) in trades
            .iter()
            .filter(|(pf, _)| portfolio["pfId"] == pf.as_str())
        {
            let shares = match row["type"].as_str() {
                Some("BUY") => amount(row, "quantity"),
                Some("SELL") => -amount(row, "quantity"),
                _ => continue,
            };
            // A fixed, fictional rate lets tests distinguish Yahoo cash from raw trade totals.
            let symbol = row["symbol"].as_str().unwrap_or("");
            let in_won = symbol.ends_with(".KS") || symbol.ends_with(".KQ");
            let rate = Decimal::from(1250);
            let gross = shares * amount(row, "pricePerShare");
            let converted = match (in_won, portfolio["baseCurrency"].as_str()) {
                (true, Some("USD")) => gross / rate,
                (false, Some("KRW")) => gross * rate,
                _ => gross,
            };
            balance -= converted + amount(row, "commission");
            if let (Some(symbol), Some(date)) = (row["symbol"].as_str(), row["date"].as_str()) {
                lots.entry(symbol).or_default().push((date, shares));
            }
        }
        for (symbol, lots) in lots {
            let chart = chart(symbol);
            let events = chart["chart"]["result"][0]["events"]["dividends"]
                .as_object()
                .unwrap();
            for event in events.values() {
                // Our chart timestamps fall on the same date in UTC and New York.
                let ex_date = chrono::DateTime::from_timestamp(event["date"].as_i64().unwrap(), 0)
                    .unwrap()
                    .format("%Y%m%d")
                    .to_string();
                let shares: Decimal = lots
                    .iter()
                    .filter(|(date, _)| *date < ex_date.as_str())
                    .map(|(_, shares)| shares)
                    .sum();
                if shares > Decimal::ZERO {
                    balance += shares * amount(event, "amount");
                }
            }
        }
    }

    // Keep fractional cents (e.g. a 0.195 dividend) without binary-float rounding at each row.
    serde_json::from_str(&balance.normalize().to_string()).unwrap()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            out.push(u8::from_str_radix(&text[i + 1..i + 3], 16).unwrap_or(b'?'));
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query(path: &str, name: &str) -> String {
    path.split_once('?')
        .map_or("", |(_, q)| q)
        .split('&')
        .filter_map(|p| p.split_once('='))
        .find(|(k, _)| *k == name)
        .map_or_else(String::new, |(_, v)| decode(v))
}

impl State {
    fn pf(&mut self, id: &str) -> Option<&mut Value> {
        self.portfolios.iter_mut().find(|p| p["pfId"] == id)
    }

    fn next(&mut self, prefix: &str) -> String {
        self.serial += 1;
        format!("{prefix}_n{}", self.serial)
    }

    fn renumber(&mut self) {
        for (n, (_, row)) in self
            .trades
            .iter_mut()
            .filter(|(pf, row)| pf == "p_41" && row["type"] == "BUY")
            .enumerate()
        {
            row["id"] = json!(format!("transaction_lot_{n}"));
        }
    }

    fn answer(&mut self, method: &str, path: &str, body: &str) -> (u16, String) {
        if let Some(status) = self.faults.status {
            return (status, "refused".into());
        }
        let route = path.split('?').next().unwrap_or("");
        if method != "GET" && self.faults.ignore_changes {
            let mut discarded = self.clone();
            discarded.faults.ignore_changes = false;
            return discarded.answer(method, path, body);
        }
        let body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let answer = match (method, route) {
            ("GET", "/v7/finance/desktop/portfolio") => {
                if let Some(market) = &self.market {
                    return (200, json!({"finance":{"result":[{"userId":"sample-user","portfolios":market.portfolios}]}}).to_string());
                }
                let mut portfolios = self.portfolios.clone();
                for p in &mut portfolios {
                    if p.get("cashPosition").is_some() || p.get("cashTransactions").is_some() {
                        p["cashPosition"] = cash_position(p, &self.trades);
                    }
                }
                json!({"finance": {"result": [{"userId": "sample-user", "portfolios": portfolios}]}})
            }
            ("GET", "/ws/portfolio-api/v1/portfolio/transactions") => {
                let id = query(path, "pfId");
                self.trade_reads += 1;
                if self.faults.shift_before_write && self.trade_reads == 2 {
                    self.trades
                        .retain(|(_, row)| row["id"] != "transaction_lot_0");
                    self.renumber();
                }
                let mut map = serde_json::Map::new();
                for (pf, row) in &self.trades {
                    if *pf != id {
                        continue;
                    }
                    let key = row["positionId"].as_str().unwrap_or("").to_owned();
                    let part = map
                        .entry(key)
                        .or_insert_with(|| json!({"transactions": []}));
                    part["transactions"]
                        .as_array_mut()
                        .unwrap()
                        .push(row.clone());
                }
                json!({"transactionsByPositionIdsMap": map})
            }
            ("GET", "/v1/test/getcrumb") => return (200, "sample-crumb".into()),
            ("GET", "/v1/finance/search") if self.market.is_some() => {
                let symbol = query(path, "q");
                let market = self.market.as_ref().unwrap();
                let mut row = market.charts.get(&symbol).map(|chart| {
                    let meta = &chart["chart"]["result"][0]["meta"];
                    json!({"symbol":symbol,"quoteType":meta["instrumentType"],"longname":meta["longName"],"category":meta["category"],"sector":meta["sector"]})
                }).unwrap_or_else(|| json!({}));
                if let Some(extra) = market.lookup.get(&symbol).and_then(Value::as_object) {
                    row.as_object_mut().unwrap().extend(extra.clone());
                }
                json!({"quotes":if row == json!({}) { vec![] } else { vec![row] }})
            }
            ("GET", "/v1/finance/search") => match query(path, "q").to_ascii_uppercase().as_str() {
                "005930" | "SAMSUNG ELECTRONICS" => json!({"quotes":[
                    {"symbol":"SKIP-OPTION","quoteType":"OPTION"},
                    {"symbol":"005930.KS","shortname":"Samsung Electronics","exchDisp":"KSE","quoteType":"EQUITY"},
                    {"symbol":"SKIP-COIN","quoteType":"CRYPTOCURRENCY"}
                ]}),
                "247540" => {
                    json!({"quotes":[{"symbol":"247540.KQ","longname":"EcoPro BM","exchDisp":"KOSDAQ","quoteType":"EQUITY"}]})
                }
                _ => json!({"quotes":[]}),
            },
            ("GET", r) if r.starts_with("/v8/finance/chart/") => {
                let symbol = decode(&r["/v8/finance/chart/".len()..]);
                if let Some(market) = &self.market {
                    if matches!(symbol.as_str(), "USD=X" | "BADHTTP") {
                        return (
                            422,
                            r#"{"chart":{"error":{"description":"raw-private-422"}}}"#.into(),
                        );
                    }
                    if let Some(chart) = market.charts.get(&symbol) {
                        return (200, chart.to_string());
                    }
                    return (404, "no such symbol".into());
                }
                if matches!(symbol.as_str(), "ZZZNOTREAL" | "005930" | "247540") {
                    return (404, json!({"chart":{"result":null,"error":{"code":"Not Found","description":"No data found, symbol may be delisted"}}}).to_string());
                }
                if symbol == "QUOTEFAIL" {
                    return (500, "chart service unavailable".into());
                }
                if self.faults.bad_chart == Some(symbol.as_str()) {
                    return (404, "no such symbol".into());
                }
                chart(&symbol)
            }
            (_, "/ws/portfolio-api/v1/portfolio/transaction") => {
                return self.transaction(method, path, &body);
            }
            ("PUT" | "POST", "/v6/finance/portfolio/update") => self.update(path, &body),
            ("PUT", "/v6/finance/portfolio/reorder") => {
                let order: Vec<String> = body["portfolioOrder"]
                    .as_str()
                    .unwrap_or("")
                    .split(',')
                    .map(str::to_owned)
                    .collect();
                self.portfolios
                    .sort_by_key(|p| order.iter().position(|o| p["pfId"] == o.as_str()));
                json!({"finance":{"result":self.portfolios,"error":null}})
            }
            ("POST", "/ws/portfolio-api/v1/portfolio/position/move") => {
                let (from, to) = (
                    body["fromPfId"].as_str().unwrap_or("").to_owned(),
                    body["toPfId"].as_str().unwrap_or("").to_owned(),
                );
                let symbols = body["symbols"].as_array().cloned().unwrap_or_default();
                let mut results = Vec::new();
                for symbol in symbols {
                    let target = self.pf(&to).unwrap()["positions"].as_array().unwrap();
                    let prior = target.iter().find(|p| p["symbol"] == symbol);
                    let merged = prior.is_some();
                    let pos = prior
                        .map(|p| p["posId"].clone())
                        .unwrap_or_else(|| json!(format!("moved_{}", target.len())));
                    if !self.faults.ignore_position_move {
                        self.pf(&from).unwrap()["positions"]
                            .as_array_mut()
                            .unwrap()
                            .retain(|p| p["symbol"] != symbol);
                        if !merged {
                            let rows = self.pf(&to).unwrap()["positions"].as_array_mut().unwrap();
                            rows.push(json!({"posId":pos,"symbol":symbol,"sortOrder":rows.len()}));
                        }
                        for (pf, row) in &mut self.trades {
                            if *pf == from && row["symbol"] == symbol {
                                pf.clone_from(&to);
                                row["positionId"] = pos.clone();
                            }
                        }
                    }
                    results.push(json!({"symbol":symbol,"toPositionId":pos,"merged":merged,"removedFromSource":true,"error":null}));
                }
                json!({"fromPfId":from,"toPfId":to,"allSucceeded":true,"results":results})
            }
            ("DELETE", "/v6/finance/portfolio") => {
                let id = query(path, "pfId");
                self.portfolios.retain(|p| p["pfId"] != id.as_str());
                json!({"finance":{"result":[{"pfId":id}],"error":null}})
            }
            (_, "/v6/finance/portfolio/view") => {
                let id = query(path, "viewId");
                let columns: Vec<String> = query(path, "columns")
                    .split(',')
                    .map(str::to_owned)
                    .collect();
                match method {
                    "POST" => {
                        let id = self.next("view");
                        self.views.push(json!({"viewId": id, "viewName": query(path, "viewName"), "columns": columns}));
                    }
                    "PUT" => {
                        for v in self.views.iter_mut().filter(|v| v["viewId"] == id.as_str()) {
                            v["viewName"] = json!(query(path, "viewName"));
                            v["columns"] = json!(columns);
                        }
                    }
                    "DELETE" => self.views.retain(|v| v["viewId"] != id.as_str()),
                    _ => {}
                }
                json!({"finance": {"result": self.views,"error":null}})
            }
            _ => return (404, format!("unknown {method} {route}")),
        };
        (200, answer.to_string())
    }

    fn transaction(&mut self, method: &str, path: &str, body: &Value) -> (u16, String) {
        let t = body["transaction"].clone();
        let pf = t["pfId"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| query(path, "pfId"));
        let position = t["positionId"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| query(path, "positionId"));
        let mut changed_id = t["id"].clone();
        match method {
            "POST" => {
                let pf = t["pfId"].as_str().unwrap_or("").to_owned();
                let mut row = t.clone();
                row.as_object_mut().unwrap().remove("pfId");
                row["id"] = json!(self.next("tx"));
                changed_id = row["id"].clone();
                if let Some(position) = t["positionId"].as_str().filter(|p| *p != "cash") {
                    let symbol = self
                        .pf(&pf)
                        .and_then(|p| {
                            p["positions"]
                                .as_array()?
                                .iter()
                                .find(|x| x["posId"] == position)
                                .cloned()
                        })
                        .map(|x| x["symbol"].clone());
                    row["symbol"] = symbol.unwrap_or(Value::Null);
                    self.trades.push((pf, row));
                } else {
                    row["positionId"] = json!("cash");
                    if let Some(p) = self.pf(&pf) {
                        if p["cashTransactions"].is_null() {
                            p["cashTransactions"] = json!({"transactions": []});
                        }
                        let rows = p["cashTransactions"]["transactions"]
                            .as_array_mut()
                            .unwrap();
                        rows.push(row);
                        let n = rows.len();
                        p["cashTransactions"]["totalCount"] = json!(n);
                    }
                }
            }
            "PUT" => {
                let pf_id = t["pfId"].as_str().unwrap_or("");
                let row = match t["positionId"].as_str() {
                    None | Some("cash") => self
                        .pf(pf_id)
                        .and_then(|p| p["cashTransactions"]["transactions"].as_array_mut())
                        .and_then(|rows| rows.iter_mut().find(|r| r["id"] == t["id"])),
                    Some(position) => self.trades.iter_mut().find_map(|(pf, row)| {
                        (pf == pf_id && row["positionId"] == position && row["id"] == t["id"])
                            .then_some(row)
                    }),
                };
                if let Some(row) = row {
                    for (k, v) in t.as_object().unwrap() {
                        if k != "pfId" {
                            row[k] = v.clone();
                        }
                    }
                }
            }
            "DELETE" => {
                let id = query(path, "id");
                let position = query(path, "positionId");
                let portfolio = query(path, "pfId");
                if position.is_empty() || position == "cash" {
                    if let Some(p) = self.pf(&portfolio)
                        && let Some(rows) = p["cashTransactions"]["transactions"].as_array_mut()
                    {
                        rows.retain(|r| r["id"] != id.as_str());
                        p["cashTransactions"]["totalCount"] = json!(rows.len());
                    }
                } else {
                    self.trades.retain(|(pf, r)| {
                        pf != &portfolio || r["id"] != id.as_str() || r["positionId"] != position
                    });
                }
                if self.faults.counted_lots {
                    self.renumber();
                }
            }
            _ => return (405, "no".into()),
        }
        let rows: Vec<_> = if position.is_empty() || position == "cash" {
            self.pf(&pf).unwrap()["cashTransactions"]["transactions"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        } else {
            self.trades
                .iter()
                .filter(|(id, row)| id == &pf && row["positionId"] == position)
                .map(|(_, row)| {
                    let mut row = row.clone();
                    row["totalValue"] = json!(
                        row["quantity"].as_f64().unwrap() * row["pricePerShare"].as_f64().unwrap()
                    );
                    row
                })
                .collect()
        };
        let mut answer = json!({"transactions":rows,"offset":0,"totalCount":rows.len(),
            "missingDateCount":0,"invalidQuantityCount":0,"surplusQuantityCount":0});
        if method != "DELETE" {
            answer["newTransactionMeta"] = json!({"id":changed_id,"newPagingOffset":0});
        }
        (200, answer.to_string())
    }

    fn update(&mut self, path: &str, body: &Value) -> Value {
        let id = query(path, "pfId");
        for op in body["operations"].as_array().cloned().unwrap_or_default() {
            if query(path, "method") == "create" {
                let new = self.next("p");
                let mut made = op.clone();
                made["pfId"] = json!(new);
                made["positions"] = json!([]);
                made["cashPosition"] = Value::Null;
                self.portfolios.push(made);
                continue;
            }
            let posid = self.next("pos");
            let Some(pf) = self.pf(&id) else { continue };
            match op["operation"].as_str() {
                Some("position_insert") => pf["positions"].as_array_mut().unwrap().push(
                    json!({"posId": posid, "symbol": op["symbol"], "sortOrder": op["sortOrder"]}),
                ),
                Some("position_delete") => pf["positions"]
                    .as_array_mut()
                    .unwrap()
                    .retain(|p| p["posId"] != op["posId"]),
                Some("position_update") => {
                    for p in pf["positions"].as_array_mut().unwrap() {
                        if p["posId"] == op["posId"] {
                            p["sortOrder"] = op["sortOrder"].clone();
                        }
                    }
                }
                Some("portfolio_update") => {
                    for (k, v) in op.as_object().unwrap() {
                        if k != "operation" {
                            pf[k] = v.clone();
                        }
                    }
                }
                _ => {}
            }
        }
        let changed = if query(path, "method") == "create" {
            self.portfolios.last().cloned()
        } else {
            self.pf(&id).map(|p| p.clone())
        };
        json!({"finance":{"result":[changed],"error":null}})
    }
}

fn serve(stream: TcpStream, state: &Mutex<State>) {
    let mut reader = BufReader::new(stream);
    let mut first = String::new();
    if reader.read_line(&mut first).is_err() {
        return;
    }
    let mut words = first.split_whitespace();
    let (Some(method), Some(path)) = (words.next(), words.next()) else {
        return;
    };
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    if reader.read_exact(&mut body).is_err() {
        return;
    }
    let body = String::from_utf8_lossy(&body).into_owned();
    let (status, answer, delay_write_reply, delay_refusal_reply) = {
        let mut state = state.lock().unwrap();
        let mut entry = format!("{method} {path}");
        if !body.is_empty() {
            entry.push(' ');
            entry.push_str(&body);
        }
        state.log.push(entry);
        if method != "GET" && state.faults.drop_changes {
            return;
        }
        let (status, answer) = state.answer(method, path, &body);
        (
            status,
            answer,
            method != "GET" && state.faults.delay_write_reply,
            status == 429 && state.faults.delay_refusal_reply,
        )
    };
    if delay_write_reply {
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    if delay_refusal_reply {
        std::thread::sleep(std::time::Duration::from_millis(150));
    }
    let mut stream = reader.into_inner();
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
        answer.len()
    );
}

impl Stub {
    pub fn start(faults: Faults) -> Self {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let mut portfolios = if faults.empty { vec![] } else { portfolios() };
        let mut trades = if faults.empty { vec![] } else { trades() };
        if faults.mixed {
            mixed(&mut portfolios, &mut trades);
        }
        let counted = faults.counted_lots;
        let state = Arc::new(Mutex::new(State {
            portfolios,
            trades,
            views: vec![
                json!({"viewId": "default", "viewName": "Summary", "columns": ["price", "change"]}),
                json!({"viewId": "view_1", "viewName": "Mine", "columns": ["shares", "value"]}),
            ],
            faults,
            log: Vec::new(),
            serial: 0,
            trade_reads: 0,
            market: None,
        }));
        if counted {
            state.lock().unwrap().renumber();
        }
        let shared = state.clone();
        std::thread::spawn(move || {
            for stream in server.incoming().flatten() {
                let shared = shared.clone();
                std::thread::spawn(move || serve(stream, &shared));
            }
        });
        Self { url, state }
    }

    pub fn market_data(data: market::Data) -> Self {
        let stub = Self::start(Faults::default());
        stub.state.lock().unwrap().market = Some(data);
        stub
    }

    /// Replace the recorded trades: the portfolio's ID and the transaction as Yahoo keeps it.
    pub fn set_trades(&self, trades: Vec<(String, Value)>) {
        self.state.lock().unwrap().trades = trades;
    }

    pub fn log(&self) -> Vec<String> {
        self.state.lock().unwrap().log.clone()
    }
}

static HOMES: Mutex<u32> = Mutex::new(0);

/// A throwaway home folder, removed when dropped.
pub struct Home(pub PathBuf);

/// This crate's folder, also where the tests run on another computer.
pub fn manifest_dir() -> String {
    std::env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_owned())
}

impl Home {
    pub fn empty() -> Self {
        let n = {
            let mut n = HOMES.lock().unwrap();
            *n += 1;
            *n
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("yhfolio-test-{}-{now}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Home(dir)
    }

    /// A home with sample settings and a saved session made of made-up cookies.
    pub fn with_sample() -> Self {
        let home = Self::empty();
        home.put(".config/yhfolio/config.json", SAMPLE_CONFIG);
        home.put(
            ".config/yhfolio/accounts.json",
            r#"{"sample": {"p_41": {"buy_rate": "0.0012", "sell_rate": "0.0012", "sell_tax_rate": "0.00008",
                "dividend_tax_rate": "0.15", "dividend_tax_since": "20260901"}}}"#,
        );
        home.session("sample");
        home
    }

    pub fn session(&self, profile: &str) {
        self.put(
            &format!(".local/state/yhfolio/{profile}.json"),
            &json!({"profile": profile, "captured_ms": 1, "cookies": [
                {"name": "T", "value": SECRET, "domain": ".yahoo.com", "path": "/"},
                {"name": "Y", "value": SECRET, "domain": ".yahoo.com", "path": "/"}]})
            .to_string(),
        );
    }

    pub fn put(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Runs a binary of this tool inside this home, against the stub.
    pub fn run(&self, bin: &str, stub: &str, args: &[&str]) -> Output {
        self.command(bin, stub, args).output().unwrap()
    }

    pub fn command(&self, bin: &str, stub: &str, args: &[&str]) -> Command {
        assert!(stub.starts_with("http://127.0.0.1:"));
        // Release builds ignore YHFOLIO_STUB. Do not launch one with the sample session.
        let bin = std::env::var("YHFOLIO_TEST_BIN").unwrap_or_else(|_| bin.to_owned());
        if !cfg!(debug_assertions) || bin != env!("CARGO_BIN_EXE_yhfolio") {
            let marker = b"YHFOLIO_STUB";
            assert!(
                cfg!(debug_assertions)
                    && fs::read(&bin)
                        .is_ok_and(|image| image.windows(marker.len()).any(|s| s == marker)),
                "The stand-in requires the debug yhfolio binary. Do not use --release or a release archive."
            );
        }
        let mut cmd = Command::new(bin);
        cmd.args(args)
            .current_dir(&self.0)
            .env("HOME", &self.0)
            .env("USERPROFILE", &self.0)
            .env("YHFOLIO_STUB", stub)
            .env("YHFOLIO_LANG", "en");
        cmd
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Nondefault settings to exercise profiles and custom notes.
pub const SAMPLE_CONFIG: &str = r#"{
  "profile": "sample",
  "profiles": {
    "sample": { "login": "opencli" },
    "sandbox": { "login": "opencli" }
  },
  "notes": {
    "dividend_tax": "원천징수 {symbol} {ex_date}",
    "cash_correction": "잔액 조정"
  }
}
"#;
