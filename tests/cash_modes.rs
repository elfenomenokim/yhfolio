//! Check the loopback stand-in's cash ledger against the measured Yahoo sequence.
#![forbid(unsafe_code)]

mod support;

use serde_json::{Value, json};
use support::{Faults, Home, Stub};

const PORTFOLIOS: &str = "/v7/finance/desktop/portfolio";
const UPDATE: &str = "/v6/finance/portfolio/update";
const TX: &str = "/ws/portfolio-api/v1/portfolio/transaction";
const IDS: &str = "/ws/portfolio-api/v1/portfolio/transactions";

fn request(stub: &Stub, method: &str, path: &str, body: Option<Value>) -> Value {
    let request = ureq::http::Request::builder()
        .method(method)
        .uri(format!("{}{path}", stub.url))
        .header("Content-Type", "application/json")
        .body(body.map_or_else(String::new, |v| v.to_string()))
        .unwrap();
    let text = ureq::run(request)
        .unwrap()
        .body_mut()
        .read_to_string()
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

fn portfolio(stub: &Stub, name: &str) -> Value {
    request(stub, "GET", PORTFOLIOS, None)["finance"]["result"][0]["portfolios"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["pfName"] == name)
        .unwrap()
        .clone()
}

fn assert_cash(stub: &Stub, expected: Value) {
    let p = portfolio(stub, "TEST cash");
    let actual = &p["cashPosition"];
    if expected.is_null() {
        assert!(actual.is_null(), "expected no cash, got {actual}");
    } else {
        // JSON integer and float encodings are equivalent; compare values without a tolerance.
        assert_eq!(actual.as_f64(), expected.as_f64());
    }
}

#[test]
fn measured_cash_sequence_recomputes_when_switched_to_auto() {
    let stub = Stub::start(Faults {
        empty: true,
        ..Faults::default()
    });
    request(
        &stub,
        "POST",
        &format!("{UPDATE}?method=create"),
        Some(json!({"operations": [{
            "operation": "portfolio_update", "pfName": "TEST cash", "baseCurrency": "USD",
            "cashPerformanceSettings": {"mode": "OFF"}
        }]})),
    );
    let pf = portfolio(&stub, "TEST cash");
    let id = pf["pfId"].as_str().unwrap();
    let update = |operation| {
        request(
            &stub,
            "PUT",
            &format!("{UPDATE}?pfId={id}"),
            Some(json!({"operations": [operation]})),
        );
    };
    update(json!({"operation": "position_insert", "symbol": "CASHCASE", "sortOrder": 0}));
    let pf = portfolio(&stub, "TEST cash");
    let pos = pf["positions"][0]["posId"].as_str().unwrap();
    let tx = |method, mut row: Value| {
        row["pfId"] = json!(id);
        request(&stub, method, TX, Some(json!({"transaction": row})))
    };
    let trade = |kind, date, quantity, commission| {
        tx(
            "POST",
            json!({"positionId": pos, "type": kind, "date": date, "quantity": quantity,
            "pricePerShare": if kind == "BUY" { 50 } else { 60 }, "commission": commission}),
        );
    };
    let set_mode = |mode| {
        update(json!({"operation": "portfolio_update", "cashPerformanceSettings": {"mode": mode}}))
    };
    let cash = |kind, quantity| {
        tx(
            "POST",
            json!({"type": kind, "date": "20261221", "quantity": quantity, "currency": "USD"}),
        );
    };
    let rows = || {
        request(&stub, "GET", &format!("{IDS}?pfId={id}"), None)["transactionsByPositionIdsMap"]
            [pos]["transactions"]
            .as_array()
            .unwrap()
            .clone()
    };
    let delete_trade = |row_id| {
        request(
            &stub,
            "DELETE",
            &format!("{TX}?pfId={id}&positionId={pos}&id={row_id}"),
            None,
        )
    };
    let delete_cash = |row_id| {
        request(
            &stub,
            "DELETE",
            &format!("{TX}?pfId={id}&id={row_id}"),
            None,
        )
    };

    cash("DEPOSIT", 1000);
    // The one 20261222 lot qualifies for the dividend. The two ex-date buys do not.
    trade("BUY", "20261222", 1, 0);
    trade("BUY", "20261224", 2, 0);
    trade("BUY", "20261224", 3, 1);
    trade("BUY", "20261224", 1, 1);
    trade("BUY", "20261223", 1, 0);
    trade("BUY", "20261223", 1, 0);
    trade("SELL", "20261228", 1, 1);
    trade("SELL", "20261228", 1, 1);
    assert_cash(&stub, json!(1000));

    set_mode("AUTO");
    assert_cash(&stub, json!(666.195));
    trade("BUY", "20261222", 1, 1);
    assert_cash(&stub, json!(615.39));
    trade("SELL", "20261228", 1, 1);
    assert_cash(&stub, json!(674.39));
    delete_trade(rows().last().unwrap()["id"].as_str().unwrap());
    assert_cash(&stub, json!(615.39));

    let trades = rows();
    let last_buy = trades.last().unwrap();
    tx(
        "PUT",
        json!({"id": last_buy["id"], "positionId": pos, "date": "20261223"}),
    );
    assert_cash(&stub, json!(615.195));
    tx(
        "PUT",
        json!({"id": last_buy["id"], "positionId": pos, "commission": 1.01}),
    );
    assert_cash(&stub, json!(615.185));

    set_mode("OFF");
    assert_cash(&stub, json!(1000));
    cash("INCOME", 3);
    assert_cash(&stub, json!(1003));
    cash("WITHDRAWAL", 2);
    assert_cash(&stub, json!(1001));
    cash("FEE", 1);
    assert_cash(&stub, json!(1000));
    let pf = portfolio(&stub, "TEST cash");
    let cash_rows = pf["cashTransactions"]["transactions"].as_array().unwrap();
    tx("PUT", json!({"id": cash_rows[3]["id"], "quantity": 1.01}));
    assert_cash(&stub, json!(999.99));
    delete_cash(cash_rows[3]["id"].as_str().unwrap());
    assert_cash(&stub, json!(1001));
    set_mode("AUTO");
    assert_cash(&stub, json!(616.185));
    for row in &cash_rows[..3] {
        delete_cash(row["id"].as_str().unwrap());
    }
    assert_cash(&stub, Value::Null);
    set_mode("OFF");
    assert_cash(&stub, Value::Null);
}

#[test]
fn new_regular_and_test_portfolios_start_without_cash() {
    let stub = Stub::start(Faults {
        empty: true,
        ..Faults::default()
    });
    let home = Home::with_sample();
    for (command, name, expected_name, mode) in [
        ("create", "Fresh", "Fresh", "AUTO"),
        ("create-test", "cash", "TEST cash", "OFF"),
    ] {
        let out = home.run(
            env!("CARGO_BIN_EXE_yhfolio"),
            &stub.url,
            &[command, name, "--apply"],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let p = portfolio(&stub, expected_name);
        assert_eq!(p["cashPerformanceSettings"]["mode"], mode);
        assert_eq!(p["cashPosition"], Value::Null);
        let id = p["pfId"].as_str().unwrap();
        let out = home.run(
            env!("CARGO_BIN_EXE_yhfolio"),
            &stub.url,
            &["buy", "CASHCASE", "1", "50", "--portfolio", id, "--apply"],
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(portfolio(&stub, expected_name)["cashPosition"], Value::Null);
    }
}
