#![forbid(unsafe_code)]
mod support;

use serde_json::{Value, json};
use support::{Faults, Home, Stub};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

fn run(home: &Home, stub: &Stub, args: &[&str], code: i32) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    let out = home.run(BIN, &stub.url, &args);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(code), "{text}");
    assert!(out.stderr.is_empty());
    serde_json::from_str(&text).unwrap()
}

#[test]
fn csv_shares_the_json_plan_limit_deduplication_and_read_back() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    home.put(
        "mixed.CSV",
        concat!(
            "date,type,symbol,quantity,price,fee,note,amount,currency\n",
            "20261201,BUY,fern,7,9.75,,,,\n",
            "2026-12-15,buy,FERN,2,9.25,0,\"lot, \"\"blue\"\"\",,\n",
            "2026/12/15,SELL,MOSS,1.5,13.50,,,,\n",
            "20261216,DEPOSIT,,,,,float,25.5,\n",
            "20261216,WITHDRAWAL,,,,,,8,usd\n",
            "20261216,FEE,,,,,,1.25,USD\n",
            "20261216,INCOME,,,,,,7,USD\n",
        ),
    );
    home.put(
        "mixed.json",
        r#"{"portfolio":"p_41","trades":[
            {"type":"BUY","symbol":"FERN","date":"20261201","quantity":7,"price":9.75},
            {"type":"BUY","symbol":"FERN","date":"20261215","quantity":2,"price":9.25,"commission":0,"note":"lot, \"blue\""},
            {"type":"SELL","symbol":"MOSS","date":"20261215","quantity":1.5,"price":13.5}],
            "cash":[{"type":"DEPOSIT","date":"20261216","amount":25.5,"currency":"USD","note":"float"},
            {"type":"WITHDRAWAL","date":"20261216","amount":8,"currency":"USD"},
            {"type":"FEE","date":"20261216","amount":1.25,"currency":"USD"},
            {"type":"INCOME","date":"20261216","amount":7,"currency":"USD"}]}"#,
    );
    let preview = run(
        &home,
        &stub,
        &["add", "mixed.CSV", "--portfolio", "p_41"],
        0,
    );
    assert_eq!(preview, run(&home, &stub, &["add", "mixed.json"], 0));
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    assert_eq!(preview["data"]["plan"]["already_there_trades"], 1);

    let apply = |flags: &[&str]| {
        let mut args = vec!["add", "mixed.CSV", "--portfolio", "p_41", "--apply"];
        args.extend_from_slice(flags);
        run(&home, &stub, &args, 0)
    };
    let first = apply(&["--limit", "1"]);
    assert_eq!(
        first["data"]["read_back"]["trades"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(first["data"]["read_back"]["cash"], json!([]));
    let second = apply(&[]);
    assert_eq!(second["data"]["plan"]["already_there_trades"], 2);
    assert_eq!(
        second["data"]["read_back"]["cash"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    let third = apply(&[]);
    assert_eq!(third["yahoo_changed"], false);
    assert_eq!(third["data"]["plan"]["already_there_trades"], 3);
    assert_eq!(third["data"]["plan"]["already_there_cash"], 4);
}

#[test]
fn broker_headers_and_labels_work_in_utf8_bom_and_cp949() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    let text = concat!(
        "체결일,구분,종목코드,수량,단가,수수료,메모,무시\r\n",
        "2024/02/29,매수,FERN,\"1,234.125\",\"2,190.75\",\"1,030\",뷁,extra\r\n",
        "20261215,매도,MOSS,1,9.25,,정리,\r\n",
    );
    let (_, _, failed) = encoding_rs::EUC_KR.encode(text);
    assert!(!failed);
    let (cp949, _, _) = encoding_rs::EUC_KR.encode(text);
    let bom = format!("\u{feff}{text}");
    for bytes in [text.as_bytes(), bom.as_bytes(), cp949.as_ref()] {
        std::fs::write(home.path().join("broker.csv"), bytes).unwrap();
        let out = run(
            &home,
            &stub,
            &[
                "add",
                "broker.csv",
                "--portfolio",
                "p_41",
                "--columns",
                "date=체결일,type=구분,symbol=종목코드,quantity=수량,price=단가,fee=수수료,note=메모",
                "--types",
                "BUY=매수,SELL=매도",
            ],
            0,
        );
        let trades = out["data"]["plan"]["trades"].as_array().unwrap();
        assert_eq!(trades[0]["date"], "20240229");
        assert_eq!(trades[0]["quantity"], 1234.125);
        assert_eq!(trades[0]["price"], 2190.75);
        assert_eq!(trades[0]["commission"], 1030.0);
        assert_eq!(trades[0]["note"], "뷁");
        assert_eq!(trades[1]["type"], "SELL");
        assert!(trades[1]["commission"].is_null());
    }
}

#[test]
fn any_bad_row_cancels_the_whole_file_even_when_limited() {
    let home = Home::empty(); // CSV is refused before even checking for a saved sign-in.
    let stub = Stub::start(Faults::default());
    let mut text = b"date,type,symbol,quantity,price,fee\n20261215,BUY,FERN,1,9.25,\n\n03/04/2026,BUY,FERN,1,9.25,\n2026/02/29,BUY,FERN,1,9.25,\n20261215,BUY,FERN,\"2,01\",9.25,\n20261215,BUY,FERN,1,9.25,\"0\n20261215,BUY,FERN,1,9.25,\"0\"x\n20261215,SELL,FERN,1,9.25\n20261215,DEPOSIT,,,,\n20261215,BUY,FERN,1,9.25,-1\n".to_vec();
    text.extend_from_slice(b"20261215,BUY,FERN,1,9.25,\xff\n20261215,BUY,FERN,1,9.25,\n");
    std::fs::write(home.path().join("bad.csv"), text).unwrap();
    let out = run(
        &home,
        &stub,
        &[
            "add",
            "bad.csv",
            "--portfolio",
            "p_41",
            "--limit",
            "1",
            "--apply",
        ],
        1,
    );
    assert_eq!(out["yahoo_changed"], false);
    let message = out["error"]["message"].as_str().unwrap();
    let lines: Vec<_> = message
        .lines()
        .skip(1)
        .map(|line| line.split_once(':').unwrap().0)
        .collect();
    assert_eq!(
        lines,
        (4..=12)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
    );
    assert!(message.contains("use YYYYMMDD"));
    assert!(message.contains("invalid UTF-8 or CP949"));
    assert!(stub.log().is_empty());
}

#[test]
fn csv_options_and_headers_fail_before_a_session_is_opened() {
    let home = Home::empty();
    let stub = Stub::start(Faults::default());
    for (text, flags, message) in [
        (
            "date,type,amount\n20261201,DEPOSIT,3\n",
            vec![],
            "requires --portfolio",
        ),
        (
            "date,type,type\n",
            vec!["--portfolio", "p_41"],
            "duplicate column",
        ),
        (
            "date,type,amount\n",
            vec!["--portfolio", "p_41", "--columns", "date=Day"],
            "missing column",
        ),
        (
            "date,type,amount\n",
            vec!["--portfolio", "p_41", "--columns", "amount=type"],
            "more than one field",
        ),
        (
            "date,type,amount\n",
            vec!["--portfolio", "p_41", "--types", "BUY=FEE"],
            "must be distinct",
        ),
        (
            "date,type,amount\n",
            vec!["--portfolio", "p_41"],
            "no entries",
        ),
    ] {
        home.put("bad.csv", text);
        let mut args = vec!["add", "bad.csv"];
        args.extend(flags);
        let out = run(&home, &stub, &args, 1);
        assert!(
            out["error"]["message"].as_str().unwrap().contains(message),
            "{out}"
        );
    }
    assert!(stub.log().is_empty());
}

#[test]
fn csv_apply_stops_when_the_stub_does_not_return_the_entry() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults {
        ignore_changes: true,
        ..Faults::default()
    });
    home.put(
        "one.csv",
        "date,type,symbol,quantity,price\n20261215,BUY,FERN,2,9.25\n",
    );
    let out = run(
        &home,
        &stub,
        &["add", "one.csv", "--portfolio", "p_41", "--apply"],
        1,
    );
    assert_eq!(out["error"]["code"], "not_read_back", "{out}");
}
