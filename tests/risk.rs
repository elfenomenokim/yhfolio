//! Run the real CLI against invented, loopback-only Yahoo charts.
#![forbid(unsafe_code)]
mod support;

use serde_json::{Value, json};
use std::{collections::BTreeMap, time::Instant};
use support::{
    Home, Stub,
    market::{Data, chart, count_charts, fund, plain, portfolio},
};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

fn risk(home: &Home, stub: &Stub, flags: &[&str]) -> Value {
    let mut args = vec!["--json", "risk"];
    args.extend(flags);
    let out = home.run(BIN, &stub.url, &args);
    let doc: Value = serde_json::from_slice(&out.stdout).expect("valid output JSON");
    assert!(out.status.success(), "{doc}");
    assert_eq!(doc["yahoo_changed"], false);
    doc["data"]["risk"].clone()
}

fn close(value: &Value, expected: f64, error: f64) {
    let value = value
        .as_f64()
        .unwrap_or_else(|| panic!("number expected: {value}"));
    assert!(
        (value - expected).abs() <= error,
        "got {value}, expected {expected}"
    );
}

#[test]
fn plain_output_includes_cash_not_any_multiple() {
    let home = Home::with_sample();
    let stub = Stub::market_data(plain());
    let doc = risk(&home, &stub, &["p_41"]);
    close(&doc["capital"], 300.0, 1e-9);
    close(&doc["cash"], 100.0, 1e-9);
    close(&doc["beta"], 1.25 * 2.0 / 3.0, 0.01);
    close(&doc["beta_monthly"], 1.25 * 2.0 / 3.0, 0.04);
    close(&doc["drop_value"], -25.0, 0.3);
    close(&doc["coverage_percent"], 100.0, 1e-9);
    assert_eq!(doc["holdings"][0]["method"], "2-year weekly");
    assert_eq!(doc["benchmark"], "^GSPC");
    assert!(doc.get("macro_holdings").is_none());
    assert!(doc.get("to_confirm").is_none());
    assert!(doc["holdings"][0].get("multiple").is_none());
    let out = home.run(BIN, &stub.url, &["risk", "p_41"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    println!("Plain example:\n{text}");
    for absent in ["multiple", "leverag", "macro", "commodities", "to confirm"] {
        assert!(!text.to_lowercase().contains(absent), "{text}");
        assert!(!doc.to_string().to_lowercase().contains(absent), "{doc}");
    }
    assert!(text.contains("beta 0.83 (2-year weekly) | 0.83 (5-year monthly)"));
    assert!(text.contains("not a forecast") && text.contains("exchange-rate moves"));
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
}

#[test]
fn beta_follows_settings_underlying_weekly_blend_proxy_then_unknown() {
    let home = Home::with_sample();
    home.put(
        ".config/yhfolio/config.json",
        &json!({"profile":"sample","symbols":{
            "user":{"beta":1.7,"multiple":2,"underlying":"FERN"},
            "SPROUT2":{"multiple":2,"underlying":"FERN"},
            "THIN":{"proxy":"FERN"}
        }})
        .to_string(),
    );
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        10.0,
        &[
            ("USER", 1.0),
            ("SPROUT2", 1.0),
            ("FERN", 1.0),
            ("YOUNG", 1.0),
            ("THIN", 1.0),
            ("NEW", 1.0),
        ],
    )];
    for (symbol, slope, days) in [
        ("USER", 3.0, 1900),
        ("SPROUT2", 5.0, 1900),
        ("YOUNG", 0.6, 65),
        ("THIN", 2.0, 12),
        ("NEW", 1.0, 8),
        ("XLK", 1.0, 1900),
    ] {
        data.charts
            .insert(symbol.into(), chart(symbol, 20.0, slope, days));
    }
    data.lookup.insert(
        "YOUNG".into(),
        json!({"symbol":"YOUNG","sector":"Technology"}),
    );
    let stub = Stub::market_data(data);
    let report = risk(&home, &stub, &[]);
    let rows: BTreeMap<_, _> = report["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["symbol"].as_str().unwrap(), row))
        .collect();
    assert_eq!(rows["USER"]["method"], "settings");
    close(&rows["USER"]["beta"], 1.7, 1e-9);
    assert!(
        rows["SPROUT2"]["method"]
            .as_str()
            .unwrap()
            .starts_with("underlying FERN")
    );
    close(
        &rows["SPROUT2"]["beta"],
        rows["FERN"]["beta"].as_f64().unwrap() * 2.0,
        1e-9,
    );
    assert_eq!(rows["FERN"]["method"], "2-year weekly");
    assert!(
        rows["YOUNG"]["method"]
            .as_str()
            .unwrap()
            .contains("estimate: own")
    );
    assert!(rows["YOUNG"]["method"].as_str().unwrap().contains("XLK"));
    close(&rows["YOUNG"]["beta"], 0.6, 0.01);
    assert_eq!(rows["THIN"]["method"], "estimate: proxy FERN");
    assert_eq!(rows["NEW"]["method"], "unknown");
    assert!(rows["NEW"]["beta"].is_null());
    close(&report["coverage_percent"], 100.0 * 5.0 / 6.0, 1e-9);
    close(
        &report["unknown_weight_percent"],
        100.0 * 20.0 / 130.0,
        1e-9,
    );
    let expected = rows
        .values()
        .filter_map(|row| row["beta"].as_f64())
        .sum::<f64>()
        * 20.0
        / 110.0;
    close(&report["beta"], expected, 1e-9);
    let fern = report["exposure"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["symbol"] == "FERN")
        .unwrap();
    close(&fern["value"], 100.0, 1e-9);
    let out = home.run(BIN, &stub.url, &["risk", "p_41"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("Multiple") && text.contains("2×"));
    println!("Mixed-multiple example:\n{text}");
}

#[test]
fn a_rounded_small_rate_gives_way_to_the_exact_opposite_pair() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        0.0,
        &[("FERN", 2.0), ("123456.KS", 3.0)],
    )];
    data.charts.extend([
        ("123456.KS".into(), chart("123456.KS", 40_000.0, 1.6, 1900)),
        ("^KS11".into(), chart("^KS11", 2000.0, 1.0, 1900)),
        ("KRWUSD=X".into(), chart("KRWUSD=X", 0.0008, 0.0, 10)),
        ("KRW=X".into(), chart("KRW=X", 1332.0, 0.0, 10)),
    ]);
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &[]);
    close(&doc["fx"][0]["rate"], 1.0 / 1332.0, 1e-12);
    assert_eq!(doc["fx"][0]["yahoo_symbol"], "KRW=X");
}

#[test]
fn korean_majority_fx_margin_capital_and_all() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![
        portfolio("p_us", "USD", -50.0, &[("FERN", 2.0)]),
        portfolio("p_kr", "KRW", 25_000.0, &[("123456.KS", 3.0)]),
        portfolio("p_cash", "USD", 5.0, &[]),
    ];
    data.portfolios[2]["includeInTotalCalculation"] = json!(false);
    data.charts.extend([
        ("123456.KS".into(), chart("123456.KS", 40_000.0, 1.6, 1900)),
        ("^KS11".into(), chart("^KS11", 2000.0, 1.0, 1900)),
        ("KRWUSD=X".into(), chart("KRWUSD=X", 0.001, 0.0, 10)),
    ]);
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &[]);
    assert_eq!(doc["benchmark"], "^KS11");
    assert_eq!(doc["currency"], "USD");
    close(&doc["capital"], 135.0, 1e-8);
    close(&doc["cash"], -25.0, 1e-8);
    close(&doc["fx"][0]["rate"], 0.001, 1e-12);
    assert!(doc["fx"][0]["at"].as_str().unwrap().ends_with('Z'));
    let override_doc = risk(
        &home,
        &stub,
        &["--all", "--benchmark", "^GSPC", "--capital", "200"],
    );
    assert_eq!(override_doc["portfolios"].as_array().unwrap().len(), 3);
    assert_eq!(override_doc["benchmark"], "^GSPC");
    close(&override_doc["capital"], 200.0, 1e-8);
    close(&override_doc["cash"], -20.0, 1e-8);
    close(&risk(&home, &stub, &["p_cash"])["beta"], 0.0, 1e-8);
}

#[test]
fn bonds_and_crypto_stay_in_capital_but_not_stock_beta() {
    let home = Home::with_sample();
    home.put(
        ".config/yhfolio/config.json",
        r#"{"profile":"sample","symbols":{"DOUB":{"multiple":2,"underlying":"EXM-USD"}}}"#,
    );
    let mut data = plain();
    data.portfolios = vec![
        portfolio(
            "p_mix",
            "USD",
            20.0,
            &[("BOND", 1.0), ("DOUB", 1.0), ("MINER", 2.0)],
        ),
        portfolio("p_macro", "USD", 0.0, &[("BOND", 1.0)]),
    ];
    for (symbol, name, category) in [
        (
            "BOND",
            "Example Ultra Short-Term Bond Fund",
            "Ultrashort Bond",
        ),
        ("DOUB", "Example 2X Ether ETF", "Digital Assets"),
        ("MINER", "Gold Miners Example", "Equity Precious Metals"),
    ] {
        let mut c = chart(symbol, 20.0, 1.0, 1900);
        fund(&mut c, name, Some(category));
        data.charts.insert(symbol.into(), c);
    }
    let mut crypto = chart("EXM-USD", 20.0, 1.0, 1900);
    crypto["chart"]["result"][0]["meta"]["instrumentType"] = json!("CRYPTOCURRENCY");
    data.charts.insert("EXM-USD".into(), crypto);
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &["p_mix"]);
    close(&doc["beta"], 0.4, 1e-8);
    close(&doc["excluded_macro_weight_percent"], 40.0, 1e-8);
    close(&doc["unknown_weight_percent"], 0.0, 1e-8);
    assert_eq!(doc["holdings"][0]["symbol"], "MINER");
    assert_eq!(doc["macro_holdings"].as_array().unwrap().len(), 2);
    assert!(doc["macro_holdings"][0]["beta"].is_null());
    assert!(doc["macro_holdings"][0].get("multiple").is_none());
    close(&doc["macro_holdings"][1]["exposure"], 40.0, 1e-8);
    assert!(doc["notes"].to_string().contains("stock part only"));
    let doc = risk(&home, &stub, &["p_mix", "--include-macro"]);
    close(&doc["beta"], 1.0, 1e-8);
    assert!(doc.get("excluded_macro_weight_percent").is_none());
    close(&doc["macro_holdings"][1]["beta"], 2.0, 1e-8);
    let only_macro = risk(&home, &stub, &["p_macro"]);
    assert!(only_macro["beta"].is_null());
    assert!(
        only_macro["notes"]
            .to_string()
            .contains("No stock holdings")
    );
}

#[test]
fn risk_refetches_the_price_but_not_the_history_after_fifteen_minutes() {
    use support::market::age_chart;
    let home = Home::with_sample();
    let before = Stub::market_data(plain());
    close(&risk(&home, &before, &[])["capital"], 300.0, 1e-9);
    age_chart(&home, "s", "FERN", 16 * 60_000);
    let mut data = plain();
    data.charts
        .insert("FERN".into(), chart("FERN", 40.0, 1.25, 1900));
    let after = Stub::market_data(data);
    close(&risk(&home, &after, &[])["capital"], 500.0, 1e-9);
    let log = after.log();
    let requests: Vec<_> = log.iter().filter(|r| r.contains("/chart/")).collect();
    assert_eq!(requests.len(), 1, "{log:?}");
    assert!(requests[0].contains("FERN?range=5d"), "{log:?}");
}

#[test]
fn whole_word_and_category_classification_keeps_equity_funds_in_stock_beta() {
    let home = Home::with_sample();
    let stock = [
        ("SPLV", "Invesco S&P 500 Low Volatility ETF"),
        ("EWN", "iShares MSCI Netherlands ETF"),
        ("HEFA", "iShares Currency Hedged MSCI EAFE ETF"),
        ("FCG", "First Trust Natural Gas ETF"),
        ("BITQ", "Bitwise Crypto Industry Innovators ETF"),
    ];
    let nonstock = [
        ("USO", "United States Oil Fund, LP"),
        ("GLD", "SPDR Gold Shares"),
        ("TLT", "iShares 20+ Year Treasury Bond ETF"),
        ("SHY", "iShares 1-3 Year Treasury Bond ETF"),
        ("UUP", "Invesco DB US Dollar Index Bullish Fund"),
        ("VIXY", "ProShares VIX Short-Term Futures ETF"),
        ("IBIT", "iShares Bitcoin Trust ETF"),
        ("BITO", "ProShares Bitcoin ETF"),
    ];
    let mut data = plain();
    let symbols: Vec<_> = stock
        .iter()
        .chain(&nonstock)
        .map(|(s, _)| (*s, 1.0))
        .chain([("CATB", 1.0)])
        .collect();
    data.portfolios = vec![portfolio("p_41", "USD", 0.0, &symbols)];
    for (ticker, name) in stock.iter().chain(&nonstock) {
        let mut c = chart(ticker, 100.0, 1.0, 1900);
        fund(&mut c, name, None);
        data.charts.insert((*ticker).into(), c);
    }
    let mut misleading = chart("CATB", 100.0, 1.0, 1900);
    fund(
        &mut misleading,
        "Example Currency Hedged Equity ETF",
        Some("Short Government Bond"),
    );
    data.charts.insert("CATB".into(), misleading);
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &[]);
    let symbols = |key| {
        doc[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["symbol"].as_str().unwrap())
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert_eq!(
        symbols("holdings"),
        stock.into_iter().map(|(s, _)| s).collect()
    );
    assert_eq!(
        symbols("macro_holdings"),
        nonstock
            .into_iter()
            .map(|(s, _)| s)
            .chain(["CATB"])
            .collect()
    );
    for row in doc["macro_holdings"].as_array().unwrap() {
        assert!(row["beta"].is_null());
        let ticker = row["symbol"].as_str().unwrap();
        assert!(
            !stub
                .log()
                .iter()
                .any(|r| r.contains(&format!("/chart/{ticker}?period1="))),
            "requested beta chart for {ticker}"
        );
    }
}

#[test]
fn korean_listed_us_funds_choose_the_us_benchmark_and_group_the_same_index() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "KRW",
        30_000.0,
        &[
            ("379800.KS", 2.0),
            ("379810.KS", 1.0),
            ("449180.KS", 1.0),
            ("069500.KS", 1.0),
        ],
    )];
    for ticker in ["379800.KS", "379810.KS", "449180.KS", "069500.KS"] {
        data.charts
            .insert(ticker.into(), chart(ticker, 100_000.0, 0.2, 1900));
    }
    data.charts
        .insert("SPY".into(), chart("SPY", 500.0, 1.0, 1900));
    data.charts
        .insert("QQQ".into(), chart("QQQ", 500.0, 1.3, 1900));
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &[]);
    assert_eq!(doc["benchmark"], "^GSPC");
    assert!(
        doc["notes"]
            .to_string()
            .contains("more than half of the invested stock value tracks the US market")
    );
    let rows: BTreeMap<_, _> = doc["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["symbol"].as_str().unwrap(), row))
        .collect();
    for ticker in ["379800.KS", "449180.KS"] {
        assert!(
            rows[ticker]["method"]
                .as_str()
                .unwrap()
                .starts_with("tracks SPY")
        );
        close(&rows[ticker]["beta"], 1.0, 1e-9);
        assert!(rows[ticker].get("multiple").is_none());
    }
    assert!(
        rows["379810.KS"]["method"]
            .as_str()
            .unwrap()
            .starts_with("tracks QQQ")
    );
    close(&rows["379810.KS"]["beta"], 1.3, 0.02);
    let exposure = doc["exposure"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["symbol"] == "SPY")
        .unwrap();
    close(&exposure["value"], 300_000.0, 1e-9);
    let text = home.run(BIN, &stub.url, &["risk", "p_41"]);
    assert!(text.status.success());
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(
        !text.contains("Multiple") && !text.contains("× 1") && !text.contains("^KS11"),
        "{text}"
    );
}

#[test]
fn currency_and_other_exclusions_need_no_beta_chart_and_errors_hide_yahoo_json() {
    let home = Home::with_sample();
    home.put(
        ".config/yhfolio/config.json",
        r#"{"profile":"sample","symbols":{"BADHTTP":{"kind":"macro"}}}"#,
    );
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        25.0,
        &[("FERN", 1.0), ("USD=X", 7.0), ("BADHTTP", 1.0)],
    )];
    data.portfolios[0]["positions"][2]["currentMarketValue"] = json!(20.0);
    let stub = Stub::market_data(data);
    let output = home.run(BIN, &stub.url, &["risk", "p_41", "--json"]);
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(output.status.success(), "{text}");
    assert!(!text.contains("raw-private-422"), "{text}");
    let doc: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["data"]["risk"]["macro_holdings"][1]["symbol"], "USD=X");
    close(
        &doc["data"]["risk"]["macro_holdings"][1]["value"],
        7.0,
        1e-9,
    );
    let requests = stub.log();
    assert!(!requests.iter().any(|r| r.contains("USD%3DX")));
    let excluded: Vec<_> = requests
        .iter()
        .filter(|r| r.contains("/chart/BADHTTP?"))
        .collect();
    assert_eq!(excluded.len(), 1, "{requests:?}");
    assert!(excluded[0].contains("range=5d") && !excluded[0].contains("period1"));
}

#[test]
fn shipped_funds_combine_with_the_underlying_and_follow_its_kind() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        10.0,
        &[("NVDL", 1.0), ("NVDA", 1.0), ("TMF", 1.0)],
    )];
    for (symbol, price, slope) in [
        ("NVDL", 25.0, 1.0),
        ("NVDA", 40.0, 1.5),
        ("TMF", 10.0, 1.0),
        ("TLT", 100.0, 1.0),
    ] {
        let mut c = chart(symbol, price, slope, 1900);
        if symbol == "TLT" {
            fund(&mut c, "Treasury bond example", Some("Long Government"));
        }
        data.charts.insert(symbol.into(), c);
    }
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &[]);
    let fund = doc["holdings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["symbol"] == "NVDL")
        .unwrap();
    assert!(
        fund["method"]
            .as_str()
            .unwrap()
            .contains("underlying NVDA × 2")
    );
    assert_eq!(doc["macro_holdings"][0]["symbol"], "TMF");
    assert!(doc["macro_holdings"][0]["beta"].is_null());
    assert_eq!(doc["exposure"][0]["symbol"], "NVDA");
    close(&doc["exposure"][0]["value"], 90.0, 1e-9);
}

#[test]
fn names_are_confirmed_against_prices_before_applying_a_multiple() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        10.0,
        &[("GOOD2", 1.0), ("BAD2", 1.0)],
    )];
    for (ticker, name, slope) in [
        ("GOOD2", "Example Daily FERN Bull 2X Shares", 2.5),
        ("BAD2", "Example 2X Long FERN Daily Target ETF", 1.0),
    ] {
        let mut c = chart(ticker, 20.0, slope, 1900);
        fund(&mut c, name, Some("Equity"));
        data.charts.insert(ticker.into(), c);
    }
    let stub = Stub::market_data(data);
    let doc = risk(&home, &stub, &[]);
    assert_eq!(doc["holdings"][0]["symbol"], "BAD2");
    close(&doc["holdings"][0]["beta"], 1.0, 1e-9);
    close(&doc["holdings"][0]["exposure"], 20.0, 1e-9);
    assert!(doc["notes"].to_string().contains("not confirmed"));
    close(&doc["holdings"][1]["beta"], 2.5, 0.02);
    close(&doc["holdings"][1]["exposure"], 40.0, 1e-9);
    assert_eq!(count_charts(&stub), 4);
}

#[test]
fn twenty_five_holdings_use_one_chart_each_then_read_only_cache() {
    let home = Home::with_sample();
    let mut data = Data::default();
    let symbols: Vec<_> = (1..=25).map(|i| format!("DEMO{i}")).collect();
    let positions: Vec<_> = symbols.iter().map(|s| (s.as_str(), 1.0)).collect();
    data.portfolios
        .push(portfolio("p_41", "USD", 100.0, &positions));
    for symbol in symbols.iter().map(String::as_str).chain(["^GSPC"]) {
        data.charts
            .insert(symbol.into(), chart(symbol, 20.0, 1.0, 1900));
    }
    let stub = Stub::market_data(data);
    let clock = Instant::now();
    let doc = risk(&home, &stub, &[]);
    let cold = clock.elapsed();
    assert_eq!(count_charts(&stub), 26);
    let clock = Instant::now();
    assert_eq!(risk(&home, &stub, &[]), doc);
    let warm = clock.elapsed();
    assert_eq!(count_charts(&stub), 26);
    println!("Stand-in, 25 holdings: first {cold:?} (26 charts), second {warm:?} (0 charts)");
}

#[test]
fn an_unknown_korean_fund_can_be_confirmed_for_one_call_then_remembered_and_removed() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio("p_41", "KRW", 10_000.0, &[("001999.KS", 1.0)])];
    let mut semiconductor = chart("001999.KS", 10_000.0, -0.9, 80);
    fund(&mut semiconductor, "Example 미국필라델피아반도체", None);
    data.charts.insert("001999.KS".into(), semiconductor);
    data.charts
        .insert("SOXX".into(), chart("SOXX", 20.0, 1.6, 1900));
    let stub = Stub::market_data(data);
    let unknown = risk(&home, &stub, &["--benchmark", "^GSPC"]);
    assert!(unknown["holdings"][0]["beta"].is_null(), "{unknown}");
    let questions = unknown["to_confirm"].as_array().unwrap();
    assert_eq!(questions.len(), 1);
    assert_eq!(questions[0]["symbol"], "001999.KS");
    assert_eq!(questions[0]["name"], "Example 미국필라델피아반도체");
    assert_eq!(questions[0]["question"], "What does this fund track?");
    assert!(
        questions[0].get("proposal").is_none(),
        "80 days cannot verify a cross-market proposal"
    );
    assert_eq!(questions[0]["weight_percent"], 50.0);
    let text = home.run(BIN, &stub.url, &["risk", "--benchmark", "^GSPC"]);
    let text = String::from_utf8(text.stdout).unwrap();
    assert_eq!(text.matches("To confirm").count(), 1, "{text}");

    let chosen = risk(&home, &stub, &["--assume", "001999.KS=soxx"]);
    close(&chosen["beta"], 0.8, 0.02);
    assert!(chosen.get("to_confirm").is_none());
    assert!(
        chosen["holdings"][0]["method"]
            .as_str()
            .unwrap()
            .contains("as you said")
    );
    // Scaling the same measured effect below 0.05 hides it; just above retains it.
    let scale = questions[0]["possible_beta_change"].as_f64().unwrap() * 20_000.0;
    for (shift, expected) in [(0.049, false), (0.051, true)] {
        let capital = (scale / shift).to_string();
        let got = risk(
            &home,
            &stub,
            &["--benchmark", "^GSPC", "--capital", &capital],
        );
        assert_eq!(got.get("to_confirm").is_some(), expected, "{got}");
    }
    assert_eq!(risk(&home, &stub, &["--benchmark", "^GSPC"]), unknown);

    let before = stub.log().len();
    let set = home.run(
        BIN,
        &stub.url,
        &[
            "--json",
            "symbol",
            "set",
            "001999.ks",
            "--underlying",
            "soxx",
        ],
    );
    assert!(set.status.success(), "{:?}", set);
    let list = home.run(BIN, &stub.url, &["--json", "symbol", "list"]);
    let list: Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(list["data"]["symbols"]["001999.KS"]["underlying"], "SOXX");
    assert_eq!(
        stub.log().len(),
        before,
        "local symbol commands must not contact Yahoo"
    );
    let remembered = risk(&home, &stub, &[]);
    close(&remembered["beta"], 0.8, 0.02);
    assert!(remembered.get("to_confirm").is_none());
    let remove = home.run(BIN, &stub.url, &["symbol", "remove", "001999.KS"]);
    assert!(remove.status.success());
    let list = home.run(BIN, &stub.url, &["--json", "symbol", "list"]);
    let list: Value = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(list["data"]["symbols"], json!({}));
    assert_eq!(risk(&home, &stub, &["--benchmark", "^GSPC"]), unknown);
}

#[test]
fn temporary_assumptions_win_over_config_and_the_table_even_when_returns_disagree() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio("p_41", "USD", 0.0, &[("TQQQ", 1.0)])];
    data.charts.extend([
        ("QQQ".into(), chart("QQQ", 20.0, 1.2, 1900)),
        ("TQQQ".into(), chart("TQQQ", 20.0, -1.2, 1900)),
    ]);
    let stub = Stub::market_data(data);
    let table = risk(&home, &stub, &[]);
    close(&table["holdings"][0]["beta"], 3.6, 0.15);
    let relative = ".config/yhfolio/config.json";
    let path = home.path().join(relative);
    let config = r#"{"profile":"sample","notes":{"cash_correction":"leave this"},"symbols":{"tqqq":{"multiple":2,"proxy":"QQQ","kind":null},"OTHER":{"beta":0.8}}}"#;
    home.put(relative, config);
    close(&risk(&home, &stub, &[])["holdings"][0]["beta"], 2.4, 0.10);
    let assumed = risk(&home, &stub, &["--assume", "TQQQ=FERN*4"]);
    close(&assumed["holdings"][0]["beta"], 5.0, 0.20);
    assert!(
        assumed["notes"]
            .to_string()
            .contains("moves against FERN, not with it"),
        "{assumed}"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), config);
    let assumed = risk(
        &home,
        &stub,
        &[
            "--assume",
            "TQQQ=beta:1.1",
            "--assume",
            "TQQQ=macro",
            "--include-macro",
        ],
    );
    close(&assumed["macro_holdings"][0]["beta"], 1.1, 1e-9);
    assert!(
        assumed["notes"]
            .to_string()
            .contains("observed weekly beta")
    );

    let set = home.run(
        BIN,
        &stub.url,
        &["symbol", "set", "TQQQ", "--underlying", "FERN"],
    );
    assert!(set.status.success(), "{set:?}");
    let updated: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let original: Value = serde_json::from_str(config).unwrap();
    let mut expected = original;
    expected["symbols"]["tqqq"]["underlying"] = json!("FERN");
    assert_eq!(updated, expected);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    let damaged = "{ definitely not JSON";
    home.put(relative, damaged);
    let before = stub.log().len();
    let refused = home.run(
        BIN,
        &stub.url,
        &["--json", "symbol", "set", "TQQQ", "--multiple", "4"],
    );
    let doc: Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert!(!refused.status.success());
    assert!(
        doc["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not changed")
    );
    assert_eq!(std::fs::read_to_string(path).unwrap(), damaged);
    assert_eq!(stub.log().len(), before);
}

#[test]
fn only_the_three_largest_material_questions_are_shown() {
    let home = Home::with_sample();
    let mut data = plain();
    let samples = [
        ("KIND1", 1.0),
        ("KIND2", 2.0),
        ("KIND3", 3.0),
        ("KIND4", 4.0),
        ("TINY", 0.01),
    ];
    data.portfolios = vec![portfolio("p_41", "USD", 30.0, &samples)];
    for (ticker, _) in samples {
        let mut asset = chart(ticker, 20.0, 1.0, 1900);
        asset["chart"]["result"][0]["meta"]["instrumentType"] = Value::Null;
        data.charts.insert(ticker.into(), asset);
    }
    let stub = Stub::market_data(data);
    let report = risk(&home, &stub, &[]);
    let asked = report["to_confirm"].as_array().unwrap();
    assert_eq!(
        asked
            .iter()
            .map(|x| x["symbol"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["KIND4", "KIND3", "KIND2"]
    );
    for question in asked {
        assert!(
            question["reason"]
                .as_str()
                .unwrap()
                .contains("treated as stock")
        );
        assert_eq!(
            question["question"].as_str().unwrap().matches('?').count(),
            1
        );
    }
}

#[test]
fn sector_leverage_question_only_proposes_a_price_checked_reference_and_uses_korean() {
    let home = Home::with_sample();
    let stub = Stub::market_data(support::market::fund_questions(3.2));
    let doc = risk(&home, &stub, &[]);
    let questions = doc["to_confirm"].as_array().unwrap();
    assert_eq!(questions.len(), 1, "{doc}");
    let q = &questions[0];
    assert_eq!(q["symbol"], "XPHO");
    assert_eq!(
        q["proposal"],
        json!({"underlying":"SOXX","multiple":2.0,"kind":"stock"})
    );
    assert_eq!(
        q["question"],
        "Looks like twice the daily move of US semiconductor stocks. Use SOXX × 2?"
    );
    assert!(!q["assumption"].to_string().contains("own chart"));
    assert!(
        doc["holdings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["symbol"] == "TWIG" && r["method"].as_str().unwrap().contains("estimate"))
    );
    let ko = home
        .command(BIN, &stub.url, &["risk"])
        .env("YHFOLIO_LANG", "ko")
        .output()
        .unwrap();
    assert!(ko.status.success(), "{ko:?}");
    let text = std::str::from_utf8(&ko.stdout).unwrap();
    let block = text.split_once("확인할 종목:\n").unwrap().1.trim();
    assert_eq!(block.lines().count(), 1, "{text}");
    assert!(
        block.contains("미국 반도체 주식") && block.contains("SOXX × 2"),
        "{block}"
    );
    for absent in [
        "own (",
        "no usable proxy",
        "own chart",
        "TWIG",
        "commodities",
    ] {
        assert!(!block.contains(absent), "{block}");
    }
    assert!(text.contains("추정: 가격 이력이 짧음"), "{text}");
    assert!(
        !String::from_utf8_lossy(&ko.stderr).contains("XPHO: investment type"),
        "{ko:?}"
    );

    let assumed = risk(&home, &stub, &["--assume", "XPHO=SOXX*2"]);
    assert!(assumed.get("to_confirm").is_none(), "{assumed}");
    assert!(assumed["holdings"].to_string().contains("as you said"));

    let home = Home::with_sample();
    let stub = Stub::market_data(support::market::fund_questions(-1.8));
    let doc = risk(&home, &stub, &[]);
    assert_eq!(doc["to_confirm"][0]["symbol"], "XPHO");
    assert!(doc["to_confirm"][0].get("proposal").is_none(), "{doc}");
    assert_eq!(
        doc["to_confirm"][0]["question"],
        "What does this fund track, and by how many times?"
    );
}

#[test]
fn answered_or_saved_holdings_have_no_questions_or_unknown_type_warning() {
    let home = Home::with_sample();
    let mut data = plain();
    let chart = data.charts.get_mut("FERN").unwrap();
    chart["chart"]["result"][0]["meta"]["instrumentType"] = Value::Null;
    let stub = Stub::market_data(data);
    let run = |flags: &[&str]| {
        let mut args = vec!["--json", "risk"];
        args.extend(flags);
        let out = home.run(BIN, &stub.url, &args);
        assert!(out.status.success(), "{out:?}");
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let initial = run(&[]);
    assert_eq!(initial["data"]["risk"]["to_confirm"][0]["symbol"], "FERN");
    assert!(
        initial["warnings"]
            .to_string()
            .contains("investment type not available")
    );
    let assumed = run(&["--assume", "FERN=beta:1.1"]);
    assert!(assumed["data"]["risk"].get("to_confirm").is_none());
    assert!(
        !assumed["warnings"]
            .to_string()
            .contains("investment type not available")
    );
    let saved = home.run(BIN, &stub.url, &["symbol", "set", "FERN", "--beta", "1.1"]);
    assert!(saved.status.success(), "{saved:?}");
    let remembered = run(&[]);
    assert!(remembered["data"]["risk"].get("to_confirm").is_none());
    assert!(
        !remembered["warnings"]
            .to_string()
            .contains("investment type not available")
    );
}

#[test]
#[ignore = "run with --nocapture; hold the loopback fixture open for a real MCP conversation"]
fn fund_questions_loopback() {
    let home = Home::with_sample();
    let stub = Stub::market_data(support::market::fund_questions(3.2));
    println!("YHFOLIO_FIXTURE_HOME={}", home.path().display());
    println!("YHFOLIO_FIXTURE_URL={}", stub.url);
    println!("YHFOLIO_FIXTURE_BIN={BIN}");
    let stop = home.path().join("stop");
    println!("YHFOLIO_FIXTURE_STOP={}", stop.display());
    let deadline = Instant::now() + std::time::Duration::from_secs(600);
    while !stop.exists() && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(stop.exists(), "Timed out waiting for the conversation");
    let config = std::fs::read_to_string(home.path().join(".config/yhfolio/config.json")).unwrap();
    // Report only the public fixture's local symbol details, never its sample sign-in file.
    let config: Value = serde_json::from_str(&config).unwrap();
    println!("YHFOLIO_FIXTURE_SAVED={}", config["symbols"]["XPHO"]);
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
}

#[test]
fn allocation_text_in_both_languages() {
    let home = Home::with_sample();
    let mut data = support::market::fund_questions(3.2);
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        100.0,
        &[
            ("XPHO", 2.0),
            ("TWIG", 2.0),
            ("FERN2", 2.0),
            ("BOND", 2.0),
            ("001999.KS", 10.0),
        ],
    )];
    data.charts.extend([
        ("FERN2".into(), chart("FERN2", 35.0, 2.5, 1900)),
        ("BOND".into(), chart("BOND", 20.0, 0.2, 1900)),
        ("001999.KS".into(), chart("001999.KS", 9000.0, 1.2, 1900)),
        ("KRWUSD=X".into(), chart("KRWUSD=X", 0.001, 0.0, 20)),
    ]);
    fund(
        data.charts.get_mut("BOND").unwrap(),
        "Example Treasury ETF",
        Some("Treasury Bond"),
    );
    data.charts.get_mut("FERN2").unwrap()["chart"]["result"][0]["meta"]["marketState"] =
        json!("CLOSED");
    let stub = Stub::market_data(data);
    let risk_args = ["risk", "p_41", "--assume", "FERN2=FERN*2"];
    let rebalance_args = [
        "rebalance",
        "p_41",
        "--target",
        "FERN2=70",
        "--exposure",
        "--assume",
        "FERN2=FERN*2",
    ];
    for lang in ["ko", "en"] {
        for args in [&risk_args[..], &rebalance_args[..]] {
            let out = home
                .command(BIN, &stub.url, args)
                .env("YHFOLIO_LANG", lang)
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
            let stdout = std::str::from_utf8(&out.stdout).unwrap();
            let stderr = std::str::from_utf8(&out.stderr).unwrap();
            println!("EXAMPLE {lang} {}\n{stdout}{stderr}", args[0]);
            for internal in ["no usable proxy", "own (", "own chart"] {
                assert!(!stdout.contains(internal), "{stdout}");
            }
            if lang == "ko" {
                for english in [
                    "Benchmark",
                    "Exposure",
                    "unknown",
                    "cash",
                    "market ",
                    "warning:",
                    "as you said",
                    "2-year weekly",
                    "quote ",
                    "Multiple",
                    "To confirm",
                ] {
                    assert!(
                        !stdout.contains(english) && !stderr.contains(english),
                        "{stdout}\n{stderr}"
                    );
                }
                if args[0] == "risk" {
                    for label in [
                        "비교 지수",
                        "미국 시장",
                        "비중 계산 기준",
                        "야후 환율",
                        "FERN × 2, 2년 주간",
                        "추정: 가격 이력이 짧음",
                        "채권·원자재",
                        "베타 계산에서 뺐습니다",
                        "지수가 10% 내리면 주식 부분에서 약",
                        "확인할 종목",
                    ] {
                        assert!(stdout.contains(label), "{label}: {stdout}");
                    }
                } else {
                    for label in [
                        "기초자산 노출 기준",
                        "야후 환율",
                        "주 매수",
                        "시세 ",
                        "장 마감",
                        "말씀하신 값 반영",
                        "거래 후 현금",
                        "증권사에 주문하지 않았습니다",
                    ] {
                        assert!(stdout.contains(label), "{label}: {stdout}");
                    }
                    assert!(
                        stderr.contains("주의: 이대로 거래하면 현금 잔액이 마이너스가 됩니다."),
                        "{stderr}"
                    );
                }
            } else if args[0] == "risk" {
                assert!(stdout.contains("FERN × 2, 2-year weekly"));
            }
            let mut json_args = vec!["--json"];
            json_args.extend_from_slice(args);
            let json_run = |lang: &str| -> Value {
                let out = home
                    .command(BIN, &stub.url, &json_args)
                    .env("YHFOLIO_LANG", lang)
                    .output()
                    .unwrap();
                assert!(out.status.success(), "{out:?}");
                serde_json::from_slice(&out.stdout).unwrap()
            };
            if lang == "ko" {
                assert_eq!(json_run("ko"), json_run("en"));
            }
        }
    }
    let error = home
        .command(BIN, &stub.url, &["risk", "--drop", "110"])
        .env("YHFOLIO_LANG", "ko")
        .output()
        .unwrap();
    assert!(!error.status.success());
    assert_eq!(
        std::str::from_utf8(&error.stderr).unwrap().trim(),
        "yhfolio: 하락률은 --drop에 0부터 100까지 입력하세요."
    );
    let usage = home
        .command(
            BIN,
            &stub.url,
            &["--profile", "sample", "rebalance", "p_41"],
        )
        .env("YHFOLIO_LANG", "ko")
        .output()
        .unwrap();
    assert!(!usage.status.success());
    assert_eq!(
        std::str::from_utf8(&usage.stderr).unwrap().trim(),
        "yhfolio: 입력값을 확인하세요. 명령 사용법은 yhfolio rebalance --help에서 볼 수 있습니다."
    );
}
