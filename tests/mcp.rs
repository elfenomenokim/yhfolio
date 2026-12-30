//! The MCP server over its real pipes, against the local stand-in for Yahoo.
mod support;

use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};
use support::{Faults, Home, SECRET, Stub};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    id: u32,
}

impl Client {
    fn start(home: &Home, stub: &Stub, options: &[&str]) -> Self {
        let mut child = Command::new(BIN)
            .arg("mcp")
            .args(options)
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("YHFOLIO_STUB", &stub.url)
            .current_dir(home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut client = Self {
            child,
            input,
            output,
            id: 0,
        };
        client.ask(
            "initialize",
            json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
        );
        client.write(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn write(&mut self, message: &Value) {
        writeln!(self.input, "{message}").unwrap();
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.id += 1;
        let id = self.id;
        self.write(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(self.output.read_line(&mut line).unwrap() > 0, "closed");
            assert!(!line.contains(SECRET), "a cookie was printed: {line}");
            // Only protocol messages may stand on stdout.
            let answer: Value = serde_json::from_str(&line).unwrap();
            if answer["id"] == id {
                return answer["result"].clone();
            }
        }
    }

    fn tools(&mut self) -> Vec<String> {
        let list = self.ask("tools/list", json!({}));
        let mut names: Vec<String> = list["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        let result = self.ask("tools/call", json!({"name": name, "arguments": arguments}));
        let answer: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["isError"] == true, answer["ok"] == false, "{answer}");
        answer
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn buy(quantity: f64) -> Value {
    json!({"portfolio": "p_41", "trades": [
        {"side": "BUY", "symbol": "fern", "date": "2026-12-15", "quantity": quantity, "price": 9.5}]})
}

#[test]
fn risk_and_target_shares_are_read_only() {
    let home = Home::with_sample();
    let stub = Stub::market_data(support::market::plain());
    let mut client = Client::start(&home, &stub, &[]);
    let tools = client.ask("tools/list", json!({}));
    for name in ["yahoo_risk", "yahoo_rebalance"] {
        let tool = tools["tools"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == name)
            .unwrap();
        assert_eq!(tool["annotations"]["readOnlyHint"], true);
        let description = tool["description"].as_str().unwrap();
        if name == "yahoo_risk" {
            assert!(!description.to_lowercase().contains("leverag"));
        } else {
            assert!(
                description.contains("Default to value weight")
                    && description.contains("exposure=true")
            );
        }
    }
    let risk = client.call(
        "yahoo_risk",
        json!({"portfolios":["p_41"],"drop":15,"include_macro":true}),
    );
    assert_eq!(risk["ok"], true, "{risk}");
    assert_eq!(risk["data"]["risk"]["drop_percent"], 15.0);
    assert!(!risk.to_string().to_lowercase().contains("leverag"));
    let plan = client.call(
        "yahoo_rebalance",
        json!({"portfolio":"p_41","targets":{"FERN":45},"fractional":true}),
    );
    assert_eq!(plan["ok"], true, "{plan}");
    assert_eq!(plan["data"]["rebalance"]["cash_left"], 165.0);
    assert_eq!(plan["data"]["rebalance"]["basis"], "value_weight");
    let exposure = client.call(
        "yahoo_rebalance",
        json!({"portfolio":"p_41","targets":{"FERN":45},"exposure":true}),
    );
    assert_eq!(exposure["data"]["rebalance"]["basis"], "exposure");
    assert!(stub.log().iter().all(|r| r.starts_with("GET ")));
}

#[test]
fn risk_returns_and_tax_share_one_daily_chart_and_keep_country_explicit() {
    use support::market::{chart, plain};
    let home = Home::with_sample();
    let mut data = plain();
    for (symbol, price) in [
        ("SPY", 100.0),
        ("OLD", 25.0),
        ("MOSS", 15.0),
        ("KRW=X", 1300.0),
    ] {
        data.charts
            .insert(symbol.into(), chart(symbol, price, 1.0, 1900));
    }
    data.charts.get_mut("FERN").unwrap()["chart"]["result"][0]["events"] = json!({"dividends": {
        "d": {"date":chrono::NaiveDate::from_ymd_opt(2026,9,23).unwrap().and_hms_opt(14,0,0).unwrap().and_utc().timestamp(), "amount":0.4}
    }});
    let stub = Stub::market_data(data);
    let mut client = Client::start(&home, &stub, &[]);
    let tax_no_country = home.run(BIN, &stub.url, &["--json", "tax", "p_41", "--year", "2025"]);
    assert!(!tax_no_country.status.success());
    assert!(String::from_utf8_lossy(&tax_no_country.stdout).contains("--country kr"));
    assert!(stub.log().is_empty());
    let risk = client.call("yahoo_risk", json!({"portfolios":["p_41"]}));
    assert_eq!(risk["ok"], true, "{risk}");
    let returns = client.call("yahoo_returns", json!({"portfolio":"p_41"}));
    assert_eq!(returns["ok"], true, "{returns}");
    assert_eq!(returns["data"]["returns"]["index_symbol"], "SPY");
    assert!(
        returns["data"]["returns"]["notes"]
            .to_string()
            .contains("dividends counted"),
        "{returns}"
    );
    let tax = client.call(
        "yahoo_tax",
        json!({"portfolios":["p_41"],"country":"kr","year":2025,"other_gain":-200000}),
    );
    assert_eq!(tax["ok"], true, "{tax}");
    assert_eq!(tax["data"]["tax"]["other_gain"], -200000);
    assert!(
        tax["data"]["tax"]["first_in_first_out"]["net_gain"].is_number(),
        "{tax}"
    );
    for (args, label) in [
        (&["returns", "p_41"][..], "금액 가중 수익률"),
        (
            &["tax", "p_41", "--year", "2025", "--country", "kr"][..],
            "추정 세액",
        ),
    ] {
        let out = home
            .command(BIN, &stub.url, args)
            .env("YHFOLIO_LANG", "ko")
            .output()
            .unwrap();
        assert!(out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stdout).contains(label),
            "{:?}",
            out.stdout
        );
    }
    let english = home.run(
        BIN,
        &stub.url,
        &["tax", "p_41", "--year", "2025", "--country", "kr"],
    );
    assert!(english.status.success());
    let english = String::from_utf8(english.stdout).unwrap();
    let sales_heading = "Sales — Sample p_41";
    assert!(english.contains(sales_heading), "{english}");
    assert!(english.find("Estimated tax").unwrap() < english.find(sales_heading).unwrap());
    assert_eq!(english.matches(sales_heading).count(), 1);
    assert!(english.contains("  OLD  sold"));
    let dividends = client.call("yahoo_dividends", json!({"portfolio":"p_41"}));
    assert_eq!(dividends["ok"], true, "{dividends}");
    let log = stub.log();
    let mut symbols = std::collections::BTreeSet::new();
    for req in log
        .iter()
        .filter(|r| r.starts_with("GET /v8/finance/chart/"))
    {
        assert!(req.contains("events=div,splits"), "{req}");
        let (symbol, _) = req.split_once('?').unwrap();
        assert!(symbols.insert(symbol), "chart requested twice: {symbol}");
    }
    assert_eq!(symbols.len(), 6, "{symbols:?}");
    assert!(log.iter().all(|r| r.starts_with("GET ")));
}

#[test]
fn daily_history_extends_for_older_trades_and_stops_the_batch_on_refusal() {
    use chrono::NaiveDate;
    use yhfolio::{Config, Paths, Session};
    let home = Home::with_sample();
    let stub = Stub::market_data(support::market::plain());
    let paths = Paths::under_home(home.path());
    let config = Config::load(&paths).unwrap();
    let session = Session::open_at(&paths, &config, config.profile(), Some(&stub.url)).unwrap();
    assert!(session.history("FERN").unwrap().is_some());
    let old = NaiveDate::from_ymd_opt(2010, 1, 2).unwrap();
    let symbols = ["FERN".to_owned()].into_iter().collect();
    assert_eq!(session.histories(&symbols, old).unwrap().len(), 1);
    assert_eq!(session.histories(&symbols, old).unwrap().len(), 1);
    assert!(session.history("FERN").unwrap().is_some());
    let log = stub.log();
    assert_eq!(support::market::count_charts(&stub), 2);
    let starts: Vec<i64> = log
        .iter()
        .filter_map(|line| {
            line.split_once("period1=")?
                .1
                .split('&')
                .next()?
                .parse()
                .ok()
        })
        .collect();
    assert!(starts[1] < starts[0], "{log:?}");
    drop(session);

    let refused = Stub::start(Faults {
        status: Some(429),
        delay_refusal_reply: true,
        ..Faults::default()
    });
    let session = Session::open_at(&paths, &config, config.profile(), Some(&refused.url)).unwrap();
    let symbols = (0..12).map(|i| format!("DEMO{i}")).collect();
    assert_eq!(
        session.histories(&symbols, old).unwrap_err().code(),
        "refused"
    );
    let sent = support::market::count_charts(&refused);
    assert_eq!(sent, 4);
    assert_eq!(
        std::fs::read_to_string(paths.state_dir.join("refusals")).unwrap(),
        "1"
    );
    assert_eq!(
        session.histories(&symbols, old).unwrap_err().code(),
        "resting"
    );
    assert_eq!(support::market::count_charts(&refused), sent);
}

fn left_files(home: &Home) -> usize {
    std::fs::read_dir(home.path().join(".local/state/yhfolio"))
        .unwrap()
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().starts_with("mcp-"))
        .count()
}

#[test]
fn saving_is_off_until_it_is_turned_on() {
    let home = Home::with_sample();
    let stub = Stub::start(Faults::default());
    let mut off = Client::start(&home, &stub, &[]);
    let tools = off.tools();
    assert!(tools.contains(&"yahoo_preview".to_owned()), "{tools:?}");
    assert!(!tools.contains(&"yahoo_save".to_owned()), "{tools:?}");
    let answer = off.call("yahoo_preview", buy(2.0));
    assert_eq!(answer["ok"], true, "{answer}");
    assert_eq!(answer["yahoo_changed"], false);
    assert!(answer["preview_id"].is_null());
    assert!(answer["next"].as_str().unwrap().contains("--allow-save"));

    let mut on = Client::start(&home, &stub, &["--allow-save"]);
    assert!(on.tools().contains(&"yahoo_save".to_owned()));
}

#[test]
fn only_a_shown_preview_is_saved_and_only_once() {
    let home = Home::with_sample();
    let stub = Stub::start(Faults::default());
    let mut client = Client::start(&home, &stub, &["--allow-save"]);
    let list = client.call("yahoo_portfolios", json!({}));
    assert_eq!(list["data"]["portfolios"][0]["id"], "p_41");
    assert_eq!(list["data"]["portfolios"][0]["symbols"], 3);

    let dividends = client.call("yahoo_dividends", json!({"portfolio": "p_41"}));
    assert_eq!(dividends["data"]["total_gross"], "15.06", "{dividends}");

    let none = client.call("yahoo_save", json!({"preview_id": 1}));
    assert_eq!(none["ok"], false);

    let preview = client.call("yahoo_preview", buy(2.0));
    assert_eq!(
        preview["data"]["plan"]["trades"].as_array().unwrap().len(),
        1
    );
    let count = |client: &mut Client| {
        client.call(
            "yahoo_transactions",
            json!({"portfolio": "p_41", "symbol": "FERN"}),
        )["data"]["total"]
            .as_u64()
            .unwrap()
    };
    let before = count(&mut client);
    let id = json!({"preview_id": preview["preview_id"]});
    let saved = client.call("yahoo_save", id.clone());
    assert_eq!(saved["yahoo_changed"], true, "{saved}");
    assert_eq!(count(&mut client), before + 1);
    // Asked again, it tells the same result and writes nothing.
    assert_eq!(client.call("yahoo_save", id), saved);
    assert_eq!(count(&mut client), before + 1);

    let again = client.call("yahoo_preview", buy(2.0));
    assert!(again["preview_id"].is_null(), "{again}");
    assert_eq!(again["data"]["plan"]["already_there_trades"], 1);
    assert_eq!(left_files(&home), 0);
}

#[test]
fn a_csv_and_a_broker_statement_are_read() {
    let home = Home::with_sample();
    let stub = Stub::start(Faults::default());
    let mut client = Client::start(&home, &stub, &["--allow-save"]);
    home.put(
        "fills.csv",
        "Day,type,symbol,quantity,price\n2026-12-15,Purchase,FERN,3,9.4\n",
    );
    let path = home.path().join("fills.csv").display().to_string();
    let answer = client.call(
        "yahoo_preview_csv",
        json!({"portfolio": "p_41", "path": path, "columns": "date=Day", "types": "BUY=Purchase"}),
    );
    assert_eq!(
        answer["data"]["plan"]["trades"].as_array().unwrap().len(),
        1,
        "{answer}"
    );
    let secret = client.call(
        "yahoo_preview_csv",
        json!({"portfolio": "p_41", "path": home.path().join(".local/state/yhfolio/sample.json")}),
    );
    assert!(
        secret["error"]["message"]
            .as_str()
            .unwrap()
            .contains(".csv")
    );

    #[cfg(unix)]
    {
        let link = home.path().join("link.csv");
        std::os::unix::fs::symlink(home.path().join(".local/state/yhfolio/sample.json"), &link)
            .unwrap();
        let linked = client.call(
            "yahoo_preview_csv",
            json!({"portfolio": "p_41", "path": link}),
        );
        assert_eq!(linked["error"]["message"], secret["error"]["message"]);
    }
    // A portfolio is a value, never an option of the command.
    let option = client.call(
        "yahoo_compare",
        json!({"portfolio": "--profile=other", "cash": 1}),
    );
    assert_eq!(
        (&option["ok"], &option["profile"]),
        (&json!(false), &json!("sample")),
        "{option}"
    );

    let compared = client.call(
        "yahoo_compare",
        json!({"portfolio": "p_41", "shares": {"FERN": 25, "MOSS": 5}, "cash": 62.75}),
    );
    assert_eq!(compared["ok"], true, "{compared}");
    assert_eq!(compared["yahoo_changed"], false);
    assert_eq!(left_files(&home), 0);
}

#[test]
fn an_ai_is_told_what_to_do_next() {
    let empty = Home::empty();
    let stub = Stub::start(Faults::default());
    let answer = Client::start(&empty, &stub, &[]).call("yahoo_portfolios", json!({}));
    assert_eq!(answer["error"]["code"], "no_session");
    assert_eq!(answer["data"], json!({}));
    assert!(answer["next"].as_str().unwrap().contains("yahoo_sign_in"));

    let home = Home::with_sample();
    let lost = Stub::start(Faults {
        drop_changes: true,
        ..Faults::default()
    });
    let mut client = Client::start(&home, &lost, &["--allow-save"]);
    let preview = client.call("yahoo_preview", buy(2.0));
    let saved = client.call("yahoo_save", json!({"preview_id": preview["preview_id"]}));
    assert_eq!(saved["error"]["code"], "unknown_result", "{saved}");
    assert!(
        saved["next"]
            .as_str()
            .unwrap()
            .contains("Do not save again")
    );

    let mut client = Client::start(&home, &stub, &[]);
    let mut bad = buy(2.0);
    bad["trades"][0]["date"] = json!("15.12.2026");
    let answer = client.call("yahoo_preview", bad);
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("YYYY-MM-DD")
    );
}

/// Yahoo takes the change but its answer is lost, and the sign-in ends before the read back.
#[test]
fn a_lost_save_is_never_answered_with_try_again() {
    let home = Home::with_sample();
    let stub = Stub::start(Faults {
        drop_changes: true,
        ..Faults::default()
    });
    let mut client = Client::start(&home, &stub, &["--allow-save"]);
    let mut entries = buy(2.0);
    // A symbol the portfolio does not list yet takes another kind of change first.
    entries["trades"][0]["symbol"] = json!("AAPL");
    let preview = client.call("yahoo_preview", entries);
    let saved = client.call("yahoo_save", json!({"preview_id": preview["preview_id"]}));
    assert_eq!(saved["yahoo_changed"], "unknown", "{saved}");
    assert!(
        saved["next"]
            .as_str()
            .unwrap()
            .contains("Do not save again"),
        "{saved}"
    );
}

#[test]
fn fund_answers_round_trip_through_mcp_and_remember_without_yahoo_access() {
    let home = Home::with_sample();
    let stub = Stub::market_data(support::market::plain());
    let mut client = Client::start(&home, &stub, &[]);
    let schema = client.ask("tools/list", json!({}));
    let tools = schema["tools"].as_array().unwrap();
    let risk = tools.iter().find(|t| t["name"] == "yahoo_risk").unwrap();
    assert!(risk["inputSchema"]["properties"].get("assume").is_some());
    let remember = tools
        .iter()
        .find(|t| t["name"] == "yahoo_remember_fund")
        .unwrap();
    assert_eq!(remember["annotations"]["readOnlyHint"], false);
    assert_eq!(remember["annotations"]["openWorldHint"], false);
    assert!(
        remember["inputSchema"]["properties"]
            .get("underlying")
            .is_some()
    );
    let base = client.call("yahoo_risk", json!({}));
    assert_eq!(base["ok"], true);
    assert!(base["data"]["risk"].get("to_confirm").is_none());
    for ticker in ["FERN", "fern"] {
        let temporary = client.call("yahoo_risk", json!({"assume":{ticker:{"beta":3.0}}}));
        assert_eq!(temporary["data"]["risk"]["beta"], 2.0, "{temporary}");
        assert_eq!(
            temporary["data"]["risk"]["holdings"][0]["method"],
            "settings; as you said"
        );
        assert_eq!(client.call("yahoo_risk", json!({})), base);
    }
    let plan = client.call(
        "yahoo_rebalance",
        json!({"portfolio":"p_41","targets":{"FERN":20},"assume":{"FERN":{"kind":"stock"}}}),
    );
    assert_eq!(
        plan["data"]["rebalance"]["targets"][0]["trades"][0]["as_you_said"],
        true
    );
    let before = stub.log().len();
    let saved = client.call(
        "yahoo_remember_fund",
        json!({"symbol":"fern","beta":3.0,"kind":"stock"}),
    );
    assert_eq!(saved["ok"], true, "{saved}");
    assert_eq!(saved["data"]["symbols"]["FERN"]["beta"], 3.0);
    assert_eq!(
        stub.log().len(),
        before,
        "remembering must not send any Yahoo request"
    );
    let report = client.call("yahoo_risk", json!({}));
    assert_eq!(report["data"]["risk"]["beta"], 2.0);
    assert!(report["data"]["risk"].get("to_confirm").is_none());
}
