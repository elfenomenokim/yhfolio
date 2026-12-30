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
