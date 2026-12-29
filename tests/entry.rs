#![forbid(unsafe_code)]
mod support;

use serde_json::Value;
use support::{Faults, Home, Stub};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

fn json(home: &Home, stub: &Stub, args: &[&str], code: i32) -> Value {
    let mut flags = args.to_vec();
    flags.push("--json");
    let out = home.run(BIN, &stub.url, &flags);
    let text = String::from_utf8(out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(code), "{text}");
    assert!(out.stderr.is_empty());
    serde_json::from_str(&text).unwrap()
}

#[test]
fn preview_keeps_input_order_while_sending_buys_first_and_explains_auto_cash() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    home.put(
        "fills.csv",
        concat!(
            "date,type,symbol,quantity,price,fee\n",
            "20261215,SELL,FERN,3,10,0.05\n",
            "20261215,BUY,FERN,1,9,0.02\n",
        ),
    );
    let mut args = vec!["add", "fills.csv", "--portfolio", "p_41"];
    let preview = json(&home, &stub, &args, 0);
    assert_eq!(preview["data"]["plan"]["trades"][0]["type"], "SELL");
    assert!(stub.log().iter().all(|r| r.starts_with("GET ")));
    args.push("--apply");
    let saved = home.run(BIN, &stub.url, &args);
    let text = String::from_utf8(saved.stdout).unwrap();
    assert!(saved.status.success(), "{text}");
    assert!(text.find("SELL 3").unwrap() < text.find("BUY 1").unwrap());
    // Cash movement: +30 -9 -0.07 in fees, minus 0.48 in earlier dividends.
    assert!(
        text.contains("Yahoo cash after saving: 83.20 USD"),
        "{text}"
    );
    assert!(text.contains("past dividends after a sale"), "{text}");
    assert!(text.contains("broker's cash balance"));
    let writes: Vec<_> = stub
        .log()
        .into_iter()
        .filter(|r| r.starts_with("POST "))
        .collect();
    assert_eq!(writes.len(), 2);
    assert!(writes[0].contains("\"BUY\"") && writes[1].contains("\"SELL\""));
}

#[test]
fn cash_warning_requires_auto_and_more_than_one_cent_after_fees_and_cash_rows() {
    let home = Home::empty();
    home.session("default");
    // The two earlier FERN dividends total 0.64 per share; 0.015625 shares earn exactly 0.01.
    for (portfolio, quantity, warn) in [
        ("p_41", "0.015625", false),
        ("p_41", "0.015626", true),
        ("p_68", "2", false),
    ] {
        let stub = Stub::start(Faults::default());
        home.put(
            "mixed.csv",
            &format!("date,type,symbol,quantity,price,fee,amount,currency\n20260103,BUY,FERN,{quantity},2,0.03,,\n20260103,DEPOSIT,,,,,3,USD\n"),
        );
        let saved = home.run(
            BIN,
            &stub.url,
            &["add", "mixed.csv", "--portfolio", portfolio, "--apply"],
        );
        let text = String::from_utf8(saved.stdout).unwrap();
        assert!(saved.status.success(), "{text}");
        assert!(text.contains("Yahoo cash after saving:"), "{text}");
        assert_eq!(text.contains("past dividends"), warn, "{text}");
    }
}

#[test]
fn a_numeric_portfolio_name_cannot_redirect_a_write() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    json(&home, &stub, &["set", "p_57", "--name", "1", "--apply"], 0);
    let before = stub.log().len();
    let result = json(
        &home,
        &stub,
        &["buy", "FERN", "1", "10", "--portfolio", "1", "--apply"],
        1,
    );
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("ambiguous")
    );
    assert!(
        stub.log()[before..]
            .iter()
            .all(|line| line.starts_with("GET "))
    );
    let clear = json(
        &home,
        &stub,
        &["buy", "FERN", "1", "10", "--portfolio", "#1"],
        0,
    );
    assert_eq!(clear["data"]["plan"]["portfolio"]["id"], "p_41");
}

#[test]
fn one_line_trades_use_the_same_duplicate_and_read_back_path() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    let base = [
        "buy",
        "fern",
        "2",
        "9.25",
        "--date",
        "2026/12/15",
        "--portfolio",
        "p_41",
        "--fee",
        "0.05",
        "--note",
        "Blue lot",
    ];
    let preview = json(&home, &stub, &base, 0);
    assert_eq!(preview["command"], "buy");
    assert_eq!(preview["mode"], "preview");
    assert_eq!(preview["data"]["plan"]["trades"][0]["commission"], 0.05);
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    let mut flags = base.to_vec();
    flags.push("--apply");
    let applied = json(&home, &stub, &flags, 0);
    assert_eq!(
        applied["data"]["read_back"]["trades"][0]["note"],
        "Blue lot"
    );
    assert_eq!(applied["yahoo_changed"], true);
    let repeated = json(&home, &stub, &flags, 0);
    assert_eq!(repeated["yahoo_changed"], false);
    assert_eq!(repeated["data"]["plan"]["already_there_trades"], 1);
    let mut changed = flags.clone();
    let fee = changed.iter().position(|s| *s == "--fee").unwrap() + 1;
    changed[fee] = "0.25";
    let mismatch = json(&home, &stub, &changed, 0);
    assert_eq!(mismatch["yahoo_changed"], false);
    let warnings = mismatch["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1);
    assert!(
        warnings[0]
            .as_str()
            .unwrap()
            .contains("fee or note differs")
    );
    let sell = json(
        &home,
        &stub,
        &["sell", "MOSS", "1", "13.75", "--portfolio", "p_41"],
        0,
    );
    let today = chrono::Local::now().format("%Y%m%d").to_string();
    assert_eq!(sell["data"]["plan"]["trades"][0]["date"], today);
    assert_eq!(sell["data"]["plan"]["trades"][0]["type"], "SELL");
    let ko = home
        .command(BIN, &stub.url, &base)
        .env("YHFOLIO_LANG", "ko")
        .output()
        .unwrap();
    assert!(
        String::from_utf8(ko.stdout)
            .unwrap()
            .contains("Duplicates skipped in this input: 1 trades")
    );
}

#[test]
fn one_line_and_files_distinguish_an_extra_fill_from_a_rerun() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    for verb in ["buy", "sell"] {
        let mut args = vec![verb, "TQQQ", "2", "20", "--portfolio", "p_41"];
        let output = home.run(BIN, &stub.url, &args);
        assert!(String::from_utf8_lossy(&output.stdout).contains("2026-12-18 (Fri)"));
        args.extend(["--date", "20261221"]);
        let explicit = json(&home, &stub, &args, 0);
        assert_eq!(explicit["data"]["plan"]["trades"][0]["date"], "20261221");
    }
    let pc = chrono::Local::now().format("%Y%m%d").to_string();
    let deposit = json(&home, &stub, &["deposit", "10", "--portfolio", "p_41"], 0);
    assert_eq!(deposit["data"]["plan"]["cash"][0]["date"], pc);

    for (mut args, key) in [
        (
            vec![
                "buy",
                "FERN",
                "18",
                "8.50",
                "--date",
                "20260102",
                "--portfolio",
                "p_41",
            ],
            "trades",
        ),
        (
            vec![
                "deposit",
                "297.05",
                "--date",
                "20250101",
                "--portfolio",
                "p_41",
            ],
            "cash",
        ),
    ] {
        let ordinary = json(&home, &stub, &args, 0);
        assert_eq!(ordinary["data"]["plan"][key].as_array().unwrap().len(), 0);
        args.push("--again");
        let again = json(&home, &stub, &args, 0);
        assert_eq!(again["yahoo_changed"], false);
        assert_eq!(again["data"]["plan"][key].as_array().unwrap().len(), 1);
        args.push("--apply");
        let saved = json(&home, &stub, &args, 0);
        assert_eq!(saved["data"]["read_back"][key].as_array().unwrap().len(), 1);
    }
    home.put(
        "two.csv",
        "date,type,symbol,quantity,price\n20261215,BUY,MOSS,2,7\n20261215,BUY,MOSS,2,7\n",
    );
    let file = ["add", "two.csv", "--portfolio", "p_41", "--apply"];
    let saved = json(&home, &stub, &file, 0);
    assert_eq!(
        saved["data"]["read_back"]["trades"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let again = json(&home, &stub, &file, 0);
    assert_eq!(again["data"]["plan"]["already_there_trades"], 2);
    assert_eq!(again["yahoo_changed"], false);
}

#[test]
fn delisted_tickers_need_a_deliberate_override_and_future_dates_are_refused() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    let error = |args: &[&str], phrase: &str| {
        let result = json(&home, &stub, args, 1);
        assert_eq!(result["yahoo_changed"], false);
        assert!(
            result["error"]["message"]
                .as_str()
                .unwrap()
                .contains(phrase),
            "{result}"
        );
        result
    };
    error(
        &[
            "buy",
            "ZZZNOTREAL",
            "1",
            "3.50",
            "--portfolio",
            "p_41",
            "--apply",
        ],
        "Yahoo did not find ZZZNOTREAL",
    );
    let unchecked = json(
        &home,
        &stub,
        &["buy", "QUOTEFAIL", "1", "3.50", "--portfolio", "p_41"],
        0,
    );
    assert!(
        unchecked["warnings"][0]
            .as_str()
            .unwrap()
            .contains("Could not check QUOTEFAIL")
    );
    assert_eq!(unchecked["yahoo_changed"], false);
    error(
        &[
            "buy",
            "ZZZNOTREAL",
            "1",
            "3.50",
            "--portfolio",
            "p_41",
            "--allow-delisted",
            "OTHER",
            "--apply",
        ],
        "--allow-delisted ZZZNOTREAL",
    );
    let tomorrow = (chrono::Local::now().date_naive() + chrono::Days::new(1))
        .format("%Y-%m-%d")
        .to_string();
    error(
        &[
            "buy",
            "FERN",
            "1",
            "3.50",
            "--date",
            &tomorrow,
            "--portfolio",
            "p_41",
            "--apply",
        ],
        "cannot be after today",
    );
    home.put("future.csv", &format!("date,type,symbol,quantity,price\n2026-12-15,BUY,FERN,1,3.50\n{tomorrow},BUY,FERN,1,3.50\n"));
    error(
        &[
            "add",
            "future.csv",
            "--portfolio",
            "p_41",
            "--limit",
            "1",
            "--apply",
        ],
        "line 3: the date cannot be after today",
    );
    home.put("unknown.csv", "date,type,symbol,quantity,price\n2026-12-15,BUY,FERN,1,3.50\n2026-12-15,BUY,ZZZNOTREAL,1,3.50\n");
    error(
        &[
            "add",
            "unknown.csv",
            "--portfolio",
            "p_41",
            "--limit",
            "1",
            "--apply",
        ],
        "Yahoo did not find ZZZNOTREAL",
    );
    home.put("future.json", &format!(r#"{{"portfolio":"p_41","cash":[{{"type":"DEPOSIT","date":"{}","amount":20,"currency":"USD"}}]}}"#, tomorrow.replace('-', "")));
    error(&["add", "future.json", "--apply"], "date is after today");
    error(
        &["edit", "p_41", "t1", "--date", "20260230", "--apply"],
        "valid date",
    );
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    for (symbol, extra) in [
        ("QUOTEFAIL", vec![]),
        ("ZZZNOTREAL", vec!["--allow-delisted", "ZZZNOTREAL"]),
    ] {
        let mut args = vec!["buy", symbol, "1", "3.50", "--portfolio", "p_41", "--apply"];
        args.extend(extra);
        let written = json(&home, &stub, &args, 0);
        assert_eq!(written["yahoo_changed"], true);
        assert_eq!(written["data"]["read_back"]["trades"][0]["symbol"], symbol);
        assert!(written["warnings"][0].as_str().unwrap().contains(symbol));
    }
}

#[test]
fn root_help_puts_common_jobs_before_advanced_commands() {
    let home = Home::empty();
    let stub = Stub::start(Faults::default());
    for args in [&["help"][..], &["--help"][..]] {
        let out = home.run(BIN, &stub.url, args);
        assert!(out.status.success());
        let help = String::from_utf8(out.stdout).unwrap();
        let (_, rest) = help.split_once("Everyday commands:").unwrap();
        let (common, advanced) = rest.split_once("More commands:").unwrap();
        assert!(common.contains("buy, sell") && common.contains("check"));
        assert!(!common.contains("drop-test") && advanced.contains("drop-test"));
        assert!(advanced.contains("--json"));
    }
    assert!(stub.log().is_empty());
}

#[test]
fn one_line_cash_uses_the_portfolios_currency() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    let added = json(
        &home,
        &stub,
        &[
            "deposit",
            "900",
            "--date",
            "20261215",
            "--portfolio",
            "p_57",
            "--note",
            "Sample deposit",
            "--apply",
        ],
        0,
    );
    let cash = &added["data"]["read_back"]["cash"][0];
    assert_eq!(cash["type"], "DEPOSIT");
    assert_eq!(cash["currency"], "KRW");
    assert_eq!(cash["note"], "Sample deposit");
    let withdrawn = json(
        &home,
        &stub,
        &[
            "withdraw",
            "120",
            "--date",
            "2026-12-16",
            "--portfolio",
            "p_57",
            "--apply",
        ],
        0,
    );
    assert_eq!(
        withdrawn["data"]["read_back"]["cash"][0]["type"],
        "WITHDRAWAL"
    );
    assert_eq!(withdrawn["data"]["read_back"]["cash"][0]["amount"], 120.0);
}

#[test]
fn a_pipe_is_not_an_interactive_terminal() {
    let home = Home::empty();
    let stub = Stub::start(Faults::default());
    let result = json(&home, &stub, &["add"], 1);
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("needs a terminal")
    );
    let text = home.run(BIN, &stub.url, &["add"]);
    assert_eq!(text.status.code(), Some(1));
    assert!(text.stdout.is_empty());
    assert!(stub.log().is_empty());
    home.session("default");
    let missing = json(&home, &stub, &["buy", "FERN", "2", "9.25", "--apply"], 1);
    for id in ["p_41", "p_57", "p_68"] {
        assert!(missing["error"]["message"].as_str().unwrap().contains(id));
    }
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
}

#[test]
fn broker_csv_needs_no_settings_and_preserves_signed_and_fractional_balances() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    home.put(
        "balances.csv",
        "\u{feff}symbol,shares,cash\r\nFERN,25,\r\nMOSS,6,\r\nVOD.L,0.00000002,\r\n,,-10.25\r\n",
    );
    let result = json(
        &home,
        &stub,
        &["check", "Orchard", "--broker", "balances.csv"],
        0,
    );
    assert_eq!(result["data"]["comparison"]["broker_cash"], "-10.25");
    home.put(
        "higher.csv",
        "symbol,shares,cash\nFERN,25,\nMOSS,6,\n,,63.25\n",
    );
    let higher = home.run(
        BIN,
        &stub.url,
        &["check", "Orchard", "--broker", "higher.csv"],
    );
    let text = String::from_utf8(higher.stdout).unwrap();
    assert!(
        text.contains("INCOME 0.50 USD, note \"Cash adjustment\""),
        "{text}"
    );
    assert_eq!(
        result["data"]["comparison"]["share_differences"][0]["broker"],
        "0.00000002"
    );
    assert_eq!(result["yahoo_changed"], false);
    assert!(
        stub.log()
            .iter()
            .all(|line| line.starts_with("GET ") && !line.contains("/chart/"))
    );
    let result = json(
        &home,
        &stub,
        &["check", "1", "--broker", "balances.csv", "--apply"],
        1,
    );
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("read-only")
    );
}

#[test]
fn mixed_accounts_compare_authoritative_quantities_without_quotes_or_cash_guesses() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults {
        mixed: true,
        ..Faults::default()
    });
    home.put(
        "balances.csv",
        "symbol,shares,cash\nFERN,50,\nMOSS,6,\n,,62.75\n",
    );
    let current = json(
        &home,
        &stub,
        &["check", "Orchard", "--broker", "balances.csv"],
        0,
    );
    assert!(
        current["data"]["comparison"]["share_differences"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    home.put("cash-not-tracked.csv", "symbol,shares,cash\nUSD=X,0.47,\n");
    let no_cash = json(
        &home,
        &stub,
        &[
            "check",
            "mfap_illustration_long_id_abc123",
            "--broker",
            "cash-not-tracked.csv",
        ],
        0,
    );
    assert!(no_cash["data"]["comparison"]["cash_difference"].is_null());
    assert!(
        no_cash["data"]["comparison"]["share_differences"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    home.put("many.csv", "symbol,shares,cash\nSAMPLE50,0.47,\n,,0\n");
    let many = json(
        &home,
        &stub,
        &["check", "Large example", "--broker", "many.csv"],
        0,
    );
    assert!(
        many["data"]["comparison"]["share_differences"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        stub.log()
            .iter()
            .all(|line| line.starts_with("GET /v7/finance/desktop/portfolio"))
    );
}

#[test]
fn a_list_number_matches_the_menu_and_fx_does_not_create_an_overdraft() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults {
        mixed: true,
        ..Faults::default()
    });
    let listed = json(&home, &stub, &["list"], 0);
    assert_eq!(listed["data"]["portfolios"][0]["id"], "p_41");
    let plain = home.run(BIN, &stub.url, &["list"]);
    assert!(
        String::from_utf8(plain.stdout)
            .unwrap()
            .starts_with("p_41  Orchard")
    );
    home.put("fx.csv", "date,type,symbol,quantity,price,amount,currency\n20261214,BUY,005930.KS,1,32000,,\n20261215,WITHDRAWAL,,,,2,USD\n");
    let preview = json(&home, &stub, &["add", "fx.csv", "--portfolio", "1"], 0);
    assert_eq!(preview["data"]["plan"]["portfolio"]["id"], "p_41");
    let messages = preview["warnings"].to_string();
    assert!(
        messages.contains("Yahoo converts") && messages.contains("Skipped the daily cash check"),
        "{messages}"
    );
    assert!(!messages.contains("falls below zero"));
    assert!(stub.log().iter().all(|s| s.starts_with("GET ")));
    let out = home.run(BIN, &stub.url, &["show", "Market notes"]);
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("^IXIC  0") && !text.contains("  -0"),
        "{text}"
    );
}

#[test]
fn ticker_search_never_submits_a_guess_and_grouping_is_explicit() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults::default());
    for (term, expected) in [
        ("005930", "005930.KS"),
        ("247540", "247540.KQ"),
        ("samsung electronics", "005930.KS"),
        ("삼성전자", "6자리 종목 코드"),
    ] {
        let before = stub.log().len();
        let result = json(
            &home,
            &stub,
            &["buy", term, "1", "30,000", "--portfolio", "p_41", "--apply"],
            1,
        );
        let message = result["error"]["message"].as_str().unwrap();
        assert!(
            message.contains(expected)
                && !message.contains("SKIP-")
                && !message.contains("Yahoo did not find"),
            "{message}"
        );
        assert_eq!(
            stub.log()[before..]
                .iter()
                .filter(|r| r.starts_with("GET /v1/finance/search?")
                    && r.ends_with("&quotesCount=6&newsCount=0"))
                .count(),
            usize::from(term != "삼성전자")
        );
    }
    for bad in ["60,5", "1.234,56"] {
        let result = json(
            &home,
            &stub,
            &[
                "buy",
                "005930.KS",
                "1",
                bad,
                "--portfolio",
                "p_41",
                "--apply",
            ],
            1,
        );
        assert!(
            result["error"]["message"]
                .as_str()
                .unwrap()
                .contains("1,234.56")
        );
    }
    let sample = json(
        &home,
        &stub,
        &[
            "buy",
            "005930.KS",
            "1",
            "1,234,567.5",
            "--portfolio",
            "p_41",
        ],
        0,
    );
    assert_eq!(sample["data"]["plan"]["trades"][0]["price"], 1234567.5);
    assert!(stub.log().iter().all(|s| s.starts_with("GET ")));
}

#[test]
fn cross_market_trades_use_the_listing_price_and_yahoos_cash() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults {
        mixed: true,
        ..Faults::default()
    });
    json(
        &home,
        &stub,
        &["set", "p_57", "--cash-performance", "true", "--apply"],
        0,
    );
    for (portfolio, symbol, price, units, cash) in [
        ("p_41", "247540.KQ", "25,000", "KRW", "42.75 USD"),
        ("p_41", "005930.KS", "12,500", "KRW", "32.75 USD"),
        ("p_57", "TQQQ", "20", "USD", "18,000 KRW"),
    ] {
        let out = home.run(
            BIN,
            &stub.url,
            &[
                "buy",
                symbol,
                "1",
                price,
                "--portfolio",
                portfolio,
                "--apply",
            ],
        );
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{text}");
        assert!(
            text.contains(&format!("Enter the price in {units}. Yahoo converts it")),
            "{text}"
        );
        assert!(
            text.contains(&format!("Yahoo cash after saving: {cash}")),
            "{text}"
        );
        assert!(!text.contains("past dividends"));
    }
    assert!(!stub.log().iter().any(|r| r.contains("/finance/search?")));
}

#[test]
fn mixed_quote_units_are_visible_and_reuse_the_cache() {
    let home = Home::empty();
    home.session("default");
    let stub = Stub::start(Faults {
        mixed: true,
        ..Faults::default()
    });
    let args = [
        "buy",
        "VOD.L",
        "0.47",
        "12.50",
        "--portfolio",
        "Orchard",
        "--note",
        "-",
    ];
    for _ in 0..2 {
        let out = home.run(BIN, &stub.url, &args);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(out.status.success(), "{text}");
        assert!(
            text.contains("VOD.L (Vodafone Group) at 12.5 GBp"),
            "{text}"
        );
        assert!(
            text.contains("quoted in GBp; this portfolio uses USD"),
            "{text}"
        );
        assert!(!text.contains("note"));
    }
    assert_eq!(
        stub.log()
            .iter()
            .filter(|line| line.contains("/chart/VOD.L"))
            .count(),
        1
    );
    let preview = json(&home, &stub, &args, 0);
    assert!(
        preview["warnings"][0]
            .as_str()
            .unwrap()
            .contains("quoted in GBp")
    );
    let krw = home.run(
        BIN,
        &stub.url,
        &["buy", "005930.KS", "1", "20000", "--portfolio", "Empty"],
    );
    let text = String::from_utf8(krw.stdout).unwrap();
    assert!(text.contains("Current Yahoo cash: 43,000 KRW."), "{text}");
    let watch = json(
        &home,
        &stub,
        &[
            "buy",
            "BRK-B",
            "0.47",
            "2.25",
            "--portfolio",
            "Market notes",
            "--apply",
        ],
        1,
    );
    assert!(
        watch["error"]["message"]
            .as_str()
            .unwrap()
            .contains("watch list")
    );
    assert!(!watch["warnings"].as_array().unwrap().is_empty());
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
}

#[test]
fn renumbered_ids_are_read_back_by_content_and_stale_changes_are_refused() {
    use yhfolio::{Config, Fields, Paths, Session};
    let home = Home::empty();
    home.session("default");
    for edit in [false, true] {
        let stub = Stub::start(Faults {
            counted_lots: true,
            shift_before_write: true,
            ..Faults::default()
        });
        let mut session = Session::open_at(
            &Paths::under_home(home.path()),
            &Config::default(),
            "default",
            Some(&stub.url),
        )
        .unwrap();
        let error = if edit {
            let plan = session
                .plan_edit(
                    "p_41",
                    "transaction_lot_0",
                    &Fields {
                        price: Some(8.75),
                        ..Fields::default()
                    },
                )
                .unwrap();
            session.apply_edit(plan).unwrap_err()
        } else {
            let plan = session.plan_delete("p_41", "transaction_lot_0").unwrap();
            session.apply_delete(plan).unwrap_err()
        };
        assert!(error.to_string().contains("changed"), "{error}");
        assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    }
    let stub = Stub::start(Faults {
        counted_lots: true,
        ..Faults::default()
    });
    for args in [
        vec![
            "edit",
            "p_41",
            "transaction_lot_0",
            "--price",
            "8.75",
            "--apply",
        ],
        vec!["delete", "p_41", "transaction_lot_0", "--apply"],
    ] {
        let result = json(&home, &stub, &args, 1);
        assert!(
            result["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Review")
        );
        assert_eq!(result["yahoo_changed"], false);
    }
    let mut session = Session::open_at(
        &Paths::under_home(home.path()),
        &Config::default(),
        "default",
        Some(&stub.url),
    )
    .unwrap();
    let plan = session.plan_delete("p_41", "transaction_lot_0").unwrap();
    assert_eq!(session.apply_delete(plan).unwrap().quantity, Some(18.0));
    let rows = session.transactions("p_41").unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(
        rows.iter()
            .find(|row| row.id.as_deref() == Some("transaction_lot_0"))
            .unwrap()
            .quantity,
        Some(7.0)
    );
}

#[test]
fn a_template_is_local_excel_friendly_and_never_replaces_a_file() {
    let home = Home::empty();
    let stub = Stub::start(Faults::default());
    let created = json(&home, &stub, &["template", "trades.csv"], 0);
    assert_eq!(created["data"]["file"], "trades.csv");
    assert_eq!(created["yahoo_changed"], false);
    let path = home.path().join("trades.csv");
    let bytes = std::fs::read(&path).unwrap();
    assert!(
        bytes.starts_with(b"\xef\xbb\xbfdate,type,symbol,quantity,price,fee,note,amount,currency")
    );
    assert!(bytes.ends_with(b"\r\n"));
    let result = json(&home, &stub, &["template", "trades.csv"], 1);
    assert!(
        result["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cannot create trades.csv")
    );
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert!(stub.log().is_empty());
}
