//! Target shares and cash with fake quotes; no brokerage or Yahoo write is allowed.
#![forbid(unsafe_code)]
mod support;

use serde_json::Value;
use support::{
    Home, Stub,
    market::{chart, plain, portfolio},
};
const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

fn rebalance(home: &Home, stub: &Stub, args: &[&str]) -> Value {
    let mut cmd = vec!["--json", "rebalance", "p_41"];
    cmd.extend(args);
    let result = home.run(BIN, &stub.url, &cmd);
    let doc: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(result.status.success(), "{doc}");
    assert_eq!(doc["yahoo_changed"], false);
    doc["data"]["rebalance"].clone()
}

#[test]
fn rounding_fractional_and_cash_below_zero() {
    let home = Home::with_sample();
    let stub = Stub::market_data(plain());
    let doc = rebalance(&home, &stub, &["--target", "FERN=45"]);
    assert_eq!(doc["targets"][0]["trades"][0]["side"], "sell");
    assert_eq!(doc["targets"][0]["trades"][0]["shares"], 3.0);
    assert_eq!(doc["cash_left"], 160.0);
    assert!(doc["targets"][0]["trades"][0].get("multiple").is_none());
    let doc = rebalance(&home, &stub, &["--target", "FERN=45", "--fractional"]);
    assert_eq!(doc["targets"][0]["trades"][0]["shares"], 3.25);
    assert_eq!(doc["cash_left"], 165.0);
    let doc = rebalance(&home, &stub, &["--target", "FERN=150"]);
    assert_eq!(doc["overdraft"], true);
    assert_eq!(doc["cash_left"], -160.0);
    let out = home.run(
        BIN,
        &stub.url,
        &["rebalance", "p_41", "--target", "FERN=150"],
    );
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("cash below zero"));
    assert!(String::from_utf8_lossy(&out.stdout).contains("no broker order"));
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
}

#[test]
fn value_weights_use_only_the_requested_ticker_and_exposure_asks_about_multiple_holdings() {
    let home = Home::with_sample();
    home.put(".config/yhfolio/config.json", r#"{"profile":"sample","symbols":{"FERN2":{"multiple":2,"underlying":"FERN"},"PRUNE2":{"multiple":2,"underlying":"PRUNE"}}}"#);
    let mut data = plain();
    data.portfolios = vec![portfolio(
        "p_41",
        "USD",
        100.0,
        &[("FERN", 5.0), ("FERN2", 2.0), ("MOSS", 1.0)],
    )];
    data.charts.extend([
        ("FERN2".into(), chart("FERN2", 50.0, 2.0, 1900)),
        ("PRUNE2".into(), chart("PRUNE2", 20.0, 2.0, 1900)),
        ("PRUNE".into(), chart("PRUNE", 10.0, 1.0, 1900)),
        ("MOSS".into(), chart("MOSS", 100.0, 1.0, 1900)),
    ]);
    let stub = Stub::market_data(data);
    let doc = rebalance(&home, &stub, &["--target", "FERN=20"]);
    let rows = doc["targets"][0]["trades"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["symbol"], "FERN");
    assert_eq!(rows[0]["shares"], 1.0);
    let pick = home.run(
        BIN,
        &stub.url,
        &["rebalance", "p_41", "--target", "FERN=37.5", "--exposure"],
    );
    assert!(!pick.status.success());
    let message = String::from_utf8_lossy(&pick.stderr);
    assert!(message.contains("held through FERN, FERN2"), "{message}");
    assert!(!message.contains("PRUNE2"), "{message}");
    let unheld = rebalance(&home, &stub, &["--target", "PRUNE=20"]);
    assert_eq!(unheld["targets"][0]["trades"][0]["symbol"], "PRUNE");
    assert_eq!(unheld["targets"][0]["trades"][0]["shares"], 8.0);
    let doc = rebalance(
        &home,
        &stub,
        &[
            "--target",
            "PRUNE2=20",
            "FERN2=25",
            "--capital",
            "400",
            "--exposure",
        ],
    );
    assert_eq!(doc["targets"].as_array().unwrap().len(), 2);
    assert_eq!(doc["targets"][1]["trades"][0]["shares"], 2.0);
}

#[test]
fn a_sixty_percent_fund_target_means_value_weight_unless_exposure_is_requested() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio("p_41", "USD", 50.0, &[("TQQQ", 95.0)])];
    data.charts.extend([
        ("TQQQ".into(), chart("TQQQ", 10.0, 3.0, 1900)),
        ("QQQ".into(), chart("QQQ", 30.0, 1.0, 1900)),
    ]);
    let stub = Stub::market_data(data);
    let weight = rebalance(&home, &stub, &["--target", "TQQQ=60"]);
    assert_eq!(weight["basis"], "value_weight");
    assert_eq!(weight["targets"][0]["now_percent"], 95.0);
    assert_eq!(weight["targets"][0]["trades"][0]["shares"], 35.0);
    assert_eq!(weight["cash_left"], 400.0);
    let exposure = rebalance(&home, &stub, &["--target", "TQQQ=60", "--exposure"]);
    assert_eq!(exposure["basis"], "exposure");
    assert_eq!(exposure["targets"][0]["now_percent"], 285.0);
    assert_eq!(exposure["targets"][0]["trades"][0]["shares"], 75.0);
    assert_eq!(exposure["cash_left"], 800.0);
}

#[test]
fn raising_qqq_never_buys_sqqq() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio("p_41", "USD", 9000.0, &[("SQQQ", 100.0)])];
    data.charts.extend([
        ("SQQQ".into(), chart("SQQQ", 10.0, -3.0, 1900)),
        ("QQQ".into(), chart("QQQ", 100.0, 1.0, 1900)),
    ]);
    let stub = Stub::market_data(data);
    let value = rebalance(&home, &stub, &["--target", "QQQ=50"]);
    assert_eq!(value["targets"][0]["now_percent"], 0.0);
    assert_eq!(value["targets"][0]["trades"][0]["symbol"], "QQQ");
    assert_eq!(value["targets"][0]["trades"][0]["shares"], 50.0);
    let unreachable = home.run(
        BIN,
        &stub.url,
        &["rebalance", "p_41", "--target", "QQQ=50", "--exposure"],
    );
    assert!(!unreachable.status.success());
    assert!(String::from_utf8_lossy(&unreachable.stderr).contains("requires a short position"));
    let reduce = rebalance(&home, &stub, &["--target", "QQQ=-10", "--exposure"]);
    assert_eq!(reduce["targets"][0]["trades"][0]["symbol"], "SQQQ");
    assert_eq!(reduce["targets"][0]["trades"][0]["side"], "sell");
}

#[test]
fn a_same_day_quote_expired_for_rebalance_is_refetched() {
    use support::market::age_chart;
    let home = Home::with_sample();
    let data = |price| {
        let mut data = plain();
        data.portfolios = vec![portfolio("p_41", "USD", 10000.0, &[("FERN", 10.0)])];
        let mut c = chart("FERN", price, 1.0, 100);
        c["chart"]["result"][0]["meta"]["marketState"] = serde_json::json!("CLOSED");
        data.charts.insert("FERN".into(), c);
        data
    };
    let old = Stub::market_data(data(20.0));
    let original = rebalance(&home, &old, &["--target", "FERN=50"]);
    assert_eq!(original["targets"][0]["trades"][0]["shares"], 245.0);
    age_chart(&home, "q", "FERN", 61_000);
    let now = Stub::market_data(data(40.0));
    let refreshed = rebalance(&home, &now, &["--target", "FERN=50"]);
    let row = &refreshed["targets"][0]["trades"][0];
    assert_eq!(row["shares"], 120.0);
    assert_eq!(row["price"], 40.0);
    assert_eq!(row["market_state"], "CLOSED");
    assert!(row["quote_at"].as_str().unwrap().ends_with('Z'));
    let text = home.run(BIN, &now.url, &["rebalance", "p_41", "--target", "FERN=50"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("market closed"));
}

#[test]
fn whole_shares_and_won_display_without_spurious_decimals() {
    let home = Home::with_sample();
    let mut data = plain();
    data.portfolios = vec![portfolio("p_41", "KRW", 26_000.0, &[])];
    data.charts.extend([
        ("RAM".into(), chart("RAM", 2.5, 1.0, 1900)),
        ("KRW=X".into(), chart("KRW=X", 1300.0, 1.0, 1900)),
    ]);
    let stub = Stub::market_data(data);
    let out = home.run(BIN, &stub.url, &["rebalance", "p_41", "--target", "RAM=50"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with("Value weight targets |"), "{text}");
    assert!(text.contains("buy 4 RAM: 13,000 KRW"), "{text}");
    assert!(text.contains("Yahoo FX: 1 USD = 1300 KRW"), "{text}");
}

#[test]
fn call_only_exposure_assumption_sizes_the_exact_fund() {
    let home = Home::with_sample();
    let mut data = plain();
    data.charts
        .insert("SPRIG".into(), chart("SPRIG", 10.0, 1.0, 1900));
    let stub = Stub::market_data(data);
    let doc = rebalance(
        &home,
        &stub,
        &[
            "--exposure",
            "--target",
            "SPRIG=20",
            "--assume",
            "SPRIG=FERN*2",
        ],
    );
    let row = &doc["targets"][0]["trades"][0];
    assert_eq!(row["symbol"], "SPRIG");
    assert_eq!(row["shares"], 3.0);
    assert_eq!(row["as_you_said"], true);
    let no_assumption = rebalance(&home, &stub, &["--exposure", "--target", "SPRIG=20"]);
    let row = &no_assumption["targets"][0]["trades"][0];
    assert_eq!(row["shares"], 6.0);
    assert!(row.get("as_you_said").is_none());
}
