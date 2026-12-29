//! --json on every command: one document on stdout, the same exit code as the text, previews that
//! write nothing and results that say what was read back.
mod support;

use serde_json::Value;
use std::path::PathBuf;
use support::{
    Faults, Home, SECRET, Stub,
    cases::{cases, files},
};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

/// The exit codes of the text runs, as recorded from the earlier build.
fn recorded(name: &str) -> Vec<i32> {
    let golden = PathBuf::from(support::manifest_dir()).join(format!("tests/golden/{name}.txt"));
    std::fs::read_to_string(golden)
        .unwrap()
        .lines()
        .filter_map(|l| l.strip_prefix("exit ")?.parse().ok())
        .collect()
}

fn document(out: &std::process::Output) -> Value {
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains(SECRET), "{text}");
    assert_eq!(text.lines().count(), 1, "not one document: {text}");
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[test]
fn every_command_answers_with_one_document() {
    for case in cases() {
        let home = Home::with_sample();
        files(&home);
        let stub = Stub::start((case.faults)());
        let codes = recorded(case.name);
        assert_eq!(codes.len(), case.runs.len(), "{}", case.name);
        let mut seen = 0;
        for (run, code) in case.runs.iter().zip(codes) {
            let mut args: Vec<&str> = run.split(' ').collect();
            args.push("--json");
            let out = home.run(BIN, &stub.url, &args);
            let doc = document(&out);
            let at = format!("{}: {run}: {doc}", case.name);
            assert_eq!(out.status.code(), Some(code), "{at}");
            assert_eq!(doc["ok"], code == 0, "{at}");
            assert_eq!(doc["error"].is_null(), code == 0, "{at}");
            let log = stub.log();
            let wrote = log[seen..].iter().any(|r| !r.starts_with("GET "));
            seen = log.len();
            assert_eq!(doc["yahoo_changed"] != false, wrote, "{at}");
            if doc["mode"] == "preview" {
                assert!(!wrote, "a preview wrote: {at}");
                if code == 0 {
                    assert_eq!(doc["note"], "preview: nothing was written", "{at}");
                }
            }
            if doc["mode"] == "apply" && code == 0 && wrote {
                assert_eq!(doc["note"], "written to Yahoo and read back", "{at}");
                assert!(!doc["data"]["read_back"].is_null(), "{at}");
            }
        }
    }
}

fn run(home: &Home, stub: &Stub, line: &str) -> Value {
    let args: Vec<&str> = line.split(' ').collect();
    document(&home.run(BIN, &stub.url, &args))
}

#[test]
fn the_document_carries_data_warnings_and_what_happened() {
    let home = Home::with_sample();
    files(&home);
    let stub = Stub::start(Faults::default());
    let list = run(&home, &stub, "list --json");
    assert_eq!(list["profile"], "sample");
    assert_eq!(list["data"]["portfolios"][0]["id"], "p_41");
    assert_eq!(list["data"]["portfolios"][0]["cash"], 62.75);
    let check = run(&home, &stub, "--json check p_41 --broker odd.json --adjust");
    assert_eq!(check["data"]["plan"]["share_diffs"][0]["broker"], 22);
    assert_eq!(
        check["data"]["would_enter"][0]["note"],
        "원천징수 MOSS 20261201"
    );
    assert!(
        check["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("XYZ")),
        "{check}"
    );
    let add = run(&home, &stub, "add withdraw.json --json");
    assert!(
        add["warnings"][0]
            .as_str()
            .is_some_and(|w| w.contains("below zero")),
        "{add}"
    );

    let stub = Stub::start(Faults {
        drop_changes: true,
        ..Faults::default()
    });
    let lost = run(&home, &stub, "add differs.json --apply --json");
    assert_eq!(lost["error"]["code"], "unknown_result", "{lost}");
    assert_eq!(lost["yahoo_changed"], "unknown");
    assert_eq!(lost["data"]["progress"]["attempted"], 1);
    assert_eq!(lost["data"]["progress"]["confirmed"], 0);
    assert!(lost["warnings"].as_array().unwrap().iter().any(|w| {
        w.as_str()
            .is_some_and(|s| s.contains("skips existing entries"))
    }));

    let stub = Stub::start(Faults::default());
    let differs = run(&home, &stub, "add differs.json --apply --json");
    assert_eq!(differs["error"]["code"], "shares_differ", "{differs}");
    assert_eq!(differs["yahoo_changed"], true);
    assert_eq!(differs["data"]["read_back"]["expect"][0]["same"], false);
}

#[test]
fn a_command_line_that_cannot_be_read_is_a_document_too() {
    let home = Home::with_sample();
    let stub = Stub::start(Faults::default());
    for line in ["show --json", "--json nothing", "list --json --limit x"] {
        let args: Vec<&str> = line.split(' ').collect();
        let out = home.run(BIN, &stub.url, &args);
        assert_eq!(out.status.code(), Some(2), "{line}");
        assert_eq!(document(&out)["error"]["code"], "usage", "{line}");
    }
    home.put(".config/yhfolio/config.json", "{not json");
    let broken = run(&home, &stub, "list --json");
    assert_eq!(broken["ok"], false);
    assert!(
        broken["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("config.json")),
        "{broken}"
    );
}

#[test]
fn without_settings_the_texts_and_the_profile_are_neutral() {
    let home = Home::with_sample();
    files(&home);
    std::fs::remove_file(home.path().join(".config/yhfolio/config.json")).unwrap();
    home.session("default");
    home.put(
        ".config/yhfolio/accounts.json",
        r#"{"default": {"p_41": {"buy_rate": "0", "sell_rate": "0", "sell_tax_rate": "0",
            "dividend_tax_rate": "0.15", "dividend_tax_since": "20260901"}}}"#,
    );
    let stub = Stub::start(Faults::default());
    let check = run(&home, &stub, "check p_41 --broker b.json --adjust --json");
    assert_eq!(check["profile"], "default");
    let entries = &check["data"]["would_enter"];
    // The tax of September was entered under another user's text, so it is missing under this one.
    assert_eq!(entries[0]["note"], "Dividend tax FERN 20260923", "{check}");
    assert_eq!(entries[3]["note"], "Cash correction", "{check}");
    let applied = run(
        &home,
        &stub,
        "check p_41 --broker b.json --adjust --apply --json",
    );
    assert_eq!(applied["ok"], true, "{applied}");
    let again = run(&home, &stub, "check p_41 --broker b.json --json");
    assert_eq!(
        again["data"]["would_enter"],
        serde_json::json!([]),
        "{again}"
    );
}

#[test]
fn a_library_program_reads_and_previews() {
    let examples = PathBuf::from(BIN).parent().unwrap().join("examples");
    let program = examples.join(format!("overview{}", std::env::consts::EXE_SUFFIX));
    // Plain `cargo test` builds the examples; a run of this file alone does not.
    assert!(program.is_file(), "build it first: cargo build --examples");
    let home = Home::with_sample();
    let stub = Stub::start(Faults::default());
    let out = home.run(program.to_str().unwrap(), &stub.url, &["p_41", "SEED"]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("FERN 25"), "{text}");
    assert!(text.contains("nothing was written"), "{text}");
    assert!(stub.log().iter().all(|r| r.starts_with("GET ")));
}
