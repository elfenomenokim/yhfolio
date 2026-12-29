#[path = "support/review.rs"]
mod review;
mod support;

use review::{FaultProxy, Reply};
use support::{Faults, Home, Stub};
use yhfolio::{
    AdditionWarning, Broker, Cash, Config, Fields, Orders, Paths, PortfolioSettings, Session,
    Trade, WriteProgress, WriteProgressSnapshot, day,
};

const TRADE_ACK: &str = r#"{"newTransactionMeta":{"id":"tx","newPagingOffset":0},"transactions":[{"id":"tx","type":"BUY","date":"20260109","quantity":1,"pricePerShare":8.5,"totalValue":8.5}],"offset":0,"totalCount":1,"missingDateCount":0,"invalidQuantityCount":0,"surplusQuantityCount":0}"#;
const CASH_ACK: &str = r#"{"newTransactionMeta":{"id":"fee","newPagingOffset":0},"transactions":[{"id":"fee","type":"FEE","date":"20261223","quantity":0.9,"currency":"USD"}],"offset":0,"totalCount":1,"missingDateCount":0,"invalidQuantityCount":0,"surplusQuantityCount":0}"#;

fn home() -> Home {
    let home = Home::empty();
    home.session("default");
    home
}
fn open(home: &Home, url: &str) -> Session {
    Session::open_at(
        &Paths::under_home(home.path()),
        &Config::default(),
        "default",
        Some(url),
    )
    .unwrap()
}
fn trade(date: &str, quantity: f64) -> Trade {
    Trade {
        kind: "BUY".into(),
        symbol: "FERN".into(),
        date: date.into(),
        quantity,
        price: 8.5,
        commission: None,
        note: String::new(),
    }
}
fn orders(trades: Vec<Trade>) -> Orders {
    Orders {
        portfolio: "p_41".into(),
        trades,
        cash: vec![],
        expect: Default::default(),
    }
}
fn writes(stub: &Stub) -> usize {
    stub.log().iter().filter(|s| !s.starts_with("GET ")).count()
}

#[test]
fn twenty_trade_file_request_budget() {
    let h = home();
    let stub = Stub::start(Faults::default());
    let trades: Vec<_> = (1..=20).map(|n| trade("20260109", n as f64)).collect();
    h.put(
        "twenty.json",
        &serde_json::json!({"portfolio":"p_41","trades":trades}).to_string(),
    );
    let result = h.run(
        env!("CARGO_BIN_EXE_yhfolio"),
        &stub.url,
        &["add", "twenty.json", "--apply", "--json"],
    );
    assert!(
        result.status.success(),
        "{} {}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
    let requests = stub.log();
    let gets = requests.iter().filter(|r| r.starts_with("GET ")).count();
    println!(
        "20-trade file: {} requests ({gets} GET, {} writes)",
        requests.len(),
        writes(&stub)
    );
    assert_eq!(writes(&stub), 20);
    assert_eq!(requests.len(), 28);
}

#[test]
fn stale_add_refuses_changes_to_trades_name_positions_or_cash_rows() {
    for change in ["trade", "name", "position", "cash"] {
        let stub = Stub::start(Faults::default());
        let (local, browser) = (home(), home());
        let mut session = open(&local, &stub.url);
        let mut browser = open(&browser, &stub.url);
        let input = orders(vec![trade("20260109", 1.0)]);
        let approved = session.plan_add(&input, None).unwrap();
        match change {
            "name" => {
                let plan = browser
                    .plan_settings(
                        "p_41",
                        &PortfolioSettings {
                            name: Some("Renamed".into()),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                browser.apply_settings(plan).unwrap();
            }
            "position" => {
                let plan = browser.plan_add_symbol("p_41", "NEW").unwrap();
                browser.apply_add_symbol(plan).unwrap();
            }
            "cash" => {
                let plan = browser
                    .plan_edit(
                        "p_41",
                        "c1",
                        &Fields {
                            note: Some("edited elsewhere".into()),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                browser.apply_edit(plan).unwrap();
            }
            _ => {
                let plan = browser.plan_add(&input, None).unwrap();
                browser.apply_add(plan).unwrap();
            }
        }
        let before = writes(&stub);
        assert!(
            session
                .apply_add(approved)
                .unwrap_err()
                .to_string()
                .contains("changed since the preview")
        );
        assert_eq!(writes(&stub), before);
        assert_eq!(session.write_progress(), WriteProgressSnapshot::default());
    }
}

#[test]
fn a_matching_old_fill_cannot_confirm_an_unwritten_repeat() {
    let h = home();
    let stub = Stub::start(Faults {
        ignore_changes: true,
        ..Default::default()
    });
    let mut session = open(&h, &stub.url);
    let input = orders(vec![trade("20260102", 18.0)]);
    let plan = session
        .plan_add_with_repeats(&input, None, |row| {
            assert_eq!(row.id.as_deref(), Some("t1"));
            Ok(true)
        })
        .unwrap();
    assert_eq!(plan.trades.len(), 1);
    assert!(session.apply_add(plan).is_err());
    assert_eq!(
        session.write_progress(),
        WriteProgressSnapshot {
            attempted: 1,
            confirmed: 0
        }
    );
    assert_eq!(writes(&stub), 1);
}

#[test]
fn balance_drift_invalidates_a_cash_adjustment() {
    let h = home();
    let stub = Stub::start(Faults::default());
    let proxy = FaultProxy::drifting_quotes(&stub.url);
    let mut session = open(&h, &proxy.url);
    let before = session.balance("p_41").unwrap();
    let adjustment = Cash {
        kind: "INCOME".into(),
        date: "20261218".into(),
        currency: "USD".into(),
        amount: 2.5,
        note: "Cash adjustment".into(),
    };
    assert!(
        session
            .plan_cash_adjustment(&before, adjustment)
            .is_err_and(|e| e.to_string().contains("changed since comparison"))
    );
    assert_eq!(writes(&stub), 0);
}

#[test]
fn market_valuations_and_balance_drift_do_not_invalidate_mutations() {
    let h = home();
    h.put(".config/yhfolio/accounts.json", r#"{"default":{"p_41":{"buy_rate":"0","sell_rate":"0","sell_tax_rate":"0","dividend_tax_rate":"0.15","dividend_tax_since":"20261223"}}}"#);
    let stub = Stub::start(Faults::default());
    let proxy = FaultProxy::drifting_quotes(&stub.url);
    let mut session = open(&h, &proxy.url);
    let before = session.portfolio("p_41").unwrap();
    let next = session.portfolio("p_41").unwrap();
    assert_ne!(
        before.raw["currentMarketValue"],
        next.raw["currentMarketValue"]
    );
    assert_ne!(before.cash, next.cash);
    assert_ne!(
        before.raw["positions"][0]["lots"][0]["lastUpdated"],
        next.raw["positions"][0]["lots"][0]["lastUpdated"]
    );
    let add = session
        .plan_add(&orders(vec![trade("20260109", 1.0)]), None)
        .unwrap();
    assert_eq!(session.apply_add(add).unwrap().trades.len(), 1);
    let edit = session
        .plan_edit(
            "p_41",
            "t1",
            &Fields {
                price: Some(9.25),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(session.apply_edit(edit).unwrap().price, Some(9.25));
    let delete = session.plan_delete("p_41", "t2").unwrap();
    assert_eq!(session.apply_delete(delete).unwrap().quantity, Some(7.0));
    let broker = Broker::parse(r#"{"cash":62.75,"shares":{"FERN":19,"MOSS":6}}"#).unwrap();
    let taxes = session.check("p_41", &broker).unwrap();
    assert_eq!(session.apply_check(taxes, false).unwrap().len(), 1);
    let settings = session
        .plan_settings(
            "p_41",
            &PortfolioSettings {
                name: Some("Renamed".into()),
                ..Default::default()
            },
        )
        .unwrap();
    session.apply_settings(settings).unwrap();
    let mv = session
        .plan_move("p_41", "p_57", &["FERN".to_owned()])
        .unwrap();
    session.apply_move(mv).unwrap();
    let view = session
        .plan_view("New view", "price", Some("view_1"))
        .unwrap();
    session.apply_view(view).unwrap();
    let create = session.plan_create_test("Quote drift").unwrap();
    let empty = session.apply_create(create).unwrap();
    let drop = session.plan_drop_test(&empty.id).unwrap();
    session.apply_drop_test(drop).unwrap();
}

#[test]
fn ignored_first_row_stops_before_rest_of_batch() {
    let h = home();
    let stub = Stub::start(Faults {
        ignore_changes: true,
        ..Default::default()
    });
    let mut session = open(&h, &stub.url);
    let plan = session
        .plan_add(
            &orders((1..=4).map(|n| trade("20260109", n as f64)).collect()),
            None,
        )
        .unwrap();
    assert_eq!(session.apply_add(plan).unwrap_err().code(), "not_read_back");
    assert_eq!(writes(&stub), 1);
    assert_eq!(
        session.write_progress(),
        WriteProgressSnapshot {
            attempted: 1,
            confirmed: 0
        }
    );
}

#[test]
fn counted_ids_are_checked_before_write_and_survivors_after() {
    let h = home();
    for edit in [false, true] {
        let stub = Stub::start(Faults {
            counted_lots: true,
            shift_before_write: true,
            ..Default::default()
        });
        let mut session = open(&h, &stub.url);
        let error = if edit {
            let plan = session
                .plan_edit(
                    "p_41",
                    "transaction_lot_0",
                    &Fields {
                        price: Some(12.0),
                        ..Default::default()
                    },
                )
                .unwrap();
            session.apply_edit(plan).unwrap_err()
        } else {
            let plan = session.plan_delete("p_41", "transaction_lot_0").unwrap();
            session.apply_delete(plan).unwrap_err()
        };
        assert!(error.to_string().contains("changed"), "{error}");
        assert_eq!(writes(&stub), 0);
    }
    let stub = Stub::start(Faults {
        counted_lots: true,
        ..Default::default()
    });
    let mut session = open(&h, &stub.url);
    let plan = session.plan_delete("p_41", "transaction_lot_0").unwrap();
    assert_eq!(session.apply_delete(plan).unwrap().quantity, Some(18.0));
    assert_eq!(session.write_progress().confirmed, 1);
    let survivors = session.transactions("p_41").unwrap();
    assert_eq!(survivors.len(), 4);
    assert_eq!(
        survivors
            .iter()
            .find(|r| r.id.as_deref() == Some("transaction_lot_0"))
            .unwrap()
            .quantity,
        Some(7.0)
    );
}

#[test]
fn drop_test_refuses_rename_or_entries_added_after_preview() {
    for rename in [true, false] {
        let stub = Stub::start(Faults::default());
        let (local, browser) = (home(), home());
        let mut session = open(&local, &stub.url);
        let mut browser = open(&browser, &stub.url);
        let create = session.plan_create_test("Pristine").unwrap();
        let empty = session.apply_create(create).unwrap();
        let approved = session.plan_drop_test(&empty.id).unwrap();
        if rename {
            let plan = browser
                .plan_settings(
                    &empty.id,
                    &PortfolioSettings {
                        name: Some("Live Portfolio".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            browser.apply_settings(plan).unwrap();
        } else {
            let plan = browser.plan_add_symbol(&empty.id, "MARKER").unwrap();
            browser.apply_add_symbol(plan).unwrap();
        }
        let before = writes(&stub);
        let refused = session.apply_drop_test(approved).unwrap_err().to_string();
        assert!(refused.contains("Nothing was deleted"));
        if !rename {
            assert!(refused.contains("yhfolio remove-symbol") && refused.contains("MARKER"));
        }
        assert_eq!(writes(&stub), before);
        assert!(session.portfolio(&empty.id).is_ok());
    }
}

#[test]
fn authoring_validates_calendar_and_warns_without_blocking_oversells() {
    let h = home();
    let stub = Stub::start(Faults::default());
    let mut session = open(&h, &stub.url);
    assert!(day("20240229"));
    for bad in [
        "20260230",
        "20230229",
        "20260431",
        "20991232",
        "2010101",
        "2026-01-09",
    ] {
        assert!(!day(bad), "{bad}");
    }
    assert!(
        session
            .plan_add(&orders(vec![trade("20260230", 1.0)]), None)
            .is_err()
    );
    assert!(
        session
            .plan_edit(
                "p_41",
                "t1",
                &Fields {
                    date: Some("20260230".into()),
                    ..Default::default()
                }
            )
            .is_err()
    );
    assert_eq!(writes(&stub), 0);
    let mut sale = trade("20261207", 26.0);
    sale.kind = "SELL".into();
    let plan = session.plan_add(&orders(vec![sale]), None).unwrap();
    assert!(
        matches!(&plan.typed_warnings[..], [AdditionWarning::Oversold { symbol, held, sold, .. }] if symbol == "FERN" && *held == rust_decimal::Decimal::from(25) && *sold == rust_decimal::Decimal::from(26))
    );
    assert_eq!(session.apply_add(plan).unwrap().trades.len(), 1);
}

#[test]
fn equal_fills_count_as_many_rows_but_fee_note_mismatches_are_visible() {
    let h = home();
    let stub = Stub::start(Faults::default());
    let mut session = open(&h, &stub.url);
    let mut matched = trade("20260102", 18.0);
    matched.commission = Some(0.03);
    let mut differs = matched.clone();
    differs.commission = Some(0.25);
    differs.note = "another fee".into();
    let plan = session
        .plan_add(&orders(vec![differs.clone()]), None)
        .unwrap();
    assert!(
        matches!(&plan.typed_warnings[..], [AdditionWarning::AlreadyThereDiffers { fee_yahoo: Some(old), fee_input: Some(input), .. }] if old.to_string() == "0.03" && input.to_string() == "0.25")
    );
    assert_eq!(plan.already_there_trades, 1);
    assert!(session.apply_add(plan).unwrap().trades.is_empty());
    assert_eq!(writes(&stub), 0);
    let input = orders(vec![differs, matched]);
    let plan = session.plan_add(&input, None).unwrap();
    assert!(plan.typed_warnings.is_empty());
    assert_eq!(plan.already_there_trades, 1);
    let found = session.apply_add(plan).unwrap();
    assert_eq!(found.trades[0].trade.commission, Some(0.25));
    assert_eq!(found.trades[0].trade.note, "another fee");
    let plan = session.plan_add(&input, None).unwrap();
    assert_eq!(plan.already_there_trades, 2);
    assert_eq!(writes(&stub), 1);
}

#[test]
fn read_back_returns_an_unspecified_fee_but_refuses_a_different_specified_fee() {
    for provided in [None, Some(0.03)] {
        let h = home();
        let stub = Stub::start(Faults::default());
        let proxy = FaultProxy::start(
            &stub.url,
            1,
            Reply {
                forward_first: true,
                server_fee: Some(0.75),
                ..Reply::new(200, TRADE_ACK)
            },
        );
        let mut session = open(&h, &proxy.url);
        let mut t = trade("20260109", 1.0);
        t.note = "the broker fill".into();
        t.commission = provided;
        let plan = session.plan_add(&orders(vec![t]), None).unwrap();
        let answer = session.apply_add(plan);
        if provided.is_some() {
            assert_eq!(answer.unwrap_err().code(), "not_read_back");
            assert_eq!(session.write_progress().confirmed, 0);
        } else {
            let actual = answer.unwrap();
            assert_eq!(actual.trades[0].trade.commission, Some(0.75));
            assert_eq!(actual.trades[0].trade.note, "the broker fill");
            assert_eq!(session.write_progress().confirmed, 1);
        }
    }
}

#[test]
fn decimal_share_comparison_and_cash_multiplicity_have_no_epsilon() {
    let h = home();
    let stub = Stub::start(Faults::default());
    let mut session = open(&h, &stub.url);
    let mut input = orders(vec![trade("20260109", 0.1), trade("20260109", 0.2)]);
    input.expect.insert("FERN".into(), 25.3);
    let plan = session.plan_add(&input, None).unwrap();
    assert!(session.apply_add(plan).unwrap().expect[0].same);
    input.expect.insert("FERN".into(), 25.300_000_001);
    let plan = session.plan_add(&input, None).unwrap();
    assert!(!plan.expect_after[0].same);
    let cash = |amount| Cash {
        kind: "DEPOSIT".into(),
        date: "20260109".into(),
        amount,
        currency: "USD".into(),
        note: "tiny".into(),
    };
    let mut input = orders(vec![]);
    for amount in [1e-9, 2e-9] {
        input.cash = vec![cash(amount)];
        let plan = session.plan_add(&input, None).unwrap();
        assert_eq!(plan.already_there_cash, 0);
        assert_eq!(session.apply_add(plan).unwrap().cash[0].amount, amount);
    }
}

#[test]
fn fees_use_minor_units_without_modifying_entered_amounts_or_fetching_a_quote() {
    let h = home();
    h.put(".config/yhfolio/accounts.json", r#"{"default":{"p_57":{"buy_rate":"0.0012","sell_rate":"0.0012","sell_tax_rate":"0.00008"}}}"#);
    let stub = Stub::start(Faults::default());
    let mut session = open(&h, &stub.url);
    let mut t = trade("20260109", 1.0);
    t.price = 20009.0;
    t.symbol = "005930.KS".into();
    let mut given = t.clone();
    given.commission = Some(0.5);
    let mut input = orders(vec![t, given]);
    input.portfolio = "p_57".into();
    let plan = session.plan_add(&input, None).unwrap();
    let found = session.apply_add(plan).unwrap();
    assert_eq!(found.trades[0].trade.commission, Some(24.0));
    assert_eq!(found.trades[1].trade.commission, Some(0.5));
    assert!(stub.log().iter().all(|l| !l.contains("/chart/")));
    let before = stub.log().len();
    assert!(session.cached_quote("VOD.L").is_none());
    assert_eq!(stub.log().len(), before);
    assert_eq!(
        session.quote("VOD.L").unwrap().unwrap().currency.as_deref(),
        Some("GBp")
    );
    assert_eq!(
        session.cached_quote("VOD.L").unwrap().currency.as_deref(),
        Some("GBp")
    );
    assert_eq!(stub.log().len(), before + 1);
}

#[test]
fn verify_position_view_and_tax_rather_than_an_existing_lookalike() {
    let h = home();
    let stub = Stub::start(Faults {
        ignore_position_move: true,
        ..Default::default()
    });
    let mut session = open(&h, &stub.url);
    let plan = session.plan_add_symbol("p_41", "LISTED").unwrap();
    session.apply_add_symbol(plan).unwrap();
    let plan = session
        .plan_move("p_41", "p_57", &["LISTED".to_owned()])
        .unwrap();
    assert_eq!(plan.trades, 0);
    assert_eq!(
        session.apply_move(plan).unwrap_err().code(),
        "not_read_back"
    );
    drop(session);

    let stub = Stub::start(Faults {
        ignore_changes: true,
        ..Default::default()
    });
    let mut session = open(&h, &stub.url);
    let plan = session
        .plan_view("Summary", "price,change", Some("view_1"))
        .unwrap();
    assert_eq!(
        session.apply_view(plan).unwrap_err().code(),
        "not_read_back"
    );
    let plan = session.plan_view("Summary", "price,change", None).unwrap();
    assert_eq!(
        session.apply_view(plan).unwrap_err().code(),
        "not_read_back"
    );
    drop(session);

    h.put(".config/yhfolio/accounts.json", r#"{"default":{"p_41":{"buy_rate":"0","sell_rate":"0","sell_tax_rate":"0","dividend_tax_rate":"0.15","dividend_tax_since":"20261223"}}}"#);
    let stub = Stub::start(Faults::default());
    let mut session = open(&h, &stub.url);
    let mut unrelated = orders(vec![]);
    unrelated.cash.push(Cash {
        kind: "FEE".into(),
        date: "20261223".into(),
        amount: 0.9,
        currency: "USD".into(),
        note: "unrelated".into(),
    });
    let plan = session.plan_add(&unrelated, None).unwrap();
    session.apply_add(plan).unwrap();
    drop(session);
    let proxy = FaultProxy::start(&stub.url, 1, Reply::new(200, CASH_ACK));
    let mut session = open(&h, &proxy.url);
    let broker = Broker::parse(r#"{"cash":62.75,"shares":{"FERN":25,"MOSS":6}}"#).unwrap();
    let plan = session.check("p_41", &broker).unwrap();
    assert_eq!(plan.entries(false)[0].amount, 0.9);
    assert_eq!(
        session.apply_check(plan, false).unwrap_err().code(),
        "not_read_back"
    );
    assert_eq!(
        session.write_progress(),
        WriteProgressSnapshot {
            attempted: 1,
            confirmed: 0
        }
    );
}

#[test]
fn ambiguous_replies_stop_and_read_back_once_when_possible() {
    let cases = [
        Reply::new(200, ""),
        Reply::new(200, "<html>sign in</html>"),
        Reply::new(200, "{"),
        Reply::new(200, r#"{"status":"sign in"}"#),
        Reply {
            cut: true,
            ..Reply::new(200, "{")
        },
        Reply {
            drop: true,
            ..Reply::new(200, "")
        },
        Reply {
            forward_first: true,
            ..Reply::new(200, "<html>sign in</html>")
        },
    ];
    for response in cases {
        let h = home();
        let stub = Stub::start(Faults::default());
        let proxy = FaultProxy::start(&stub.url, 4, response);
        let mut session = open(&h, &proxy.url);
        let progress = WriteProgress::default();
        session.track_progress(progress.clone());
        let plan = session
            .plan_add(
                &orders((1..=5).map(|n| trade("20260109", n as f64)).collect()),
                None,
            )
            .unwrap();
        let result = session.apply_add(plan);
        if response.forward_first {
            // The fourth response was unreadable. Only an exact read-back lets row five start.
            assert_eq!(result.unwrap().trades.len(), 5);
            let log = proxy.requests();
            let posts: Vec<_> = log
                .iter()
                .enumerate()
                .filter(|(_, r)| r.starts_with("POST "))
                .map(|(i, _)| i)
                .collect();
            assert_eq!(posts.len(), 5);
            assert_eq!(posts[4], posts[3] + 2);
            assert!(
                log[posts[3] + 1].starts_with("GET /ws/portfolio-api/v1/portfolio/transactions?")
            );
            assert_eq!(
                progress.snapshot(),
                WriteProgressSnapshot {
                    attempted: 5,
                    confirmed: 5
                }
            );
            assert_eq!(writes(&stub), 5);
            continue;
        }
        assert_eq!(result.unwrap_err().code(), "unknown_result");
        let confirmed = 3;
        assert_eq!(
            progress.snapshot(),
            WriteProgressSnapshot {
                attempted: 4,
                confirmed
            }
        );
        let requests = proxy.requests();
        let last_post = requests
            .iter()
            .rposition(|r| r.starts_with("POST "))
            .unwrap();
        assert_eq!(requests.len(), last_post + 2, "{requests:?}");
        assert!(
            requests[last_post - 2..=last_post]
                .iter()
                .all(|r| r.starts_with("POST ")),
            "{requests:?}"
        );
        assert!(
            requests[last_post + 1].starts_with("GET /ws/portfolio-api/v1/portfolio/transactions?")
        );
        assert_eq!(writes(&stub), confirmed as usize);
        progress.reset();
        assert_eq!(session.write_progress(), WriteProgressSnapshot::default());
    }
}

#[test]
fn unrecognized_symbol_insert_stops_before_the_trade() {
    let h = home();
    let stub = Stub::start(Faults::default());
    let proxy = FaultProxy::start_for(
        &stub.url,
        "/v6/finance/portfolio/update",
        1,
        Reply::new(200, "<html>sign in</html>"),
    );
    let mut session = open(&h, &proxy.url);
    let mut t = trade("20260109", 1.0);
    t.symbol = "NEW".into();
    let plan = session.plan_add(&orders(vec![t]), None).unwrap();
    assert_eq!(
        session.apply_add(plan).unwrap_err().code(),
        "unknown_result"
    );
    assert_eq!(session.changes_sent(), 1);
    assert_eq!(session.write_progress(), WriteProgressSnapshot::default());
    let log = proxy.requests();
    assert_eq!(log.iter().filter(|r| !r.starts_with("GET ")).count(), 1);
    assert!(
        log.last()
            .unwrap()
            .starts_with("GET /v7/finance/desktop/portfolio?")
    );
}

#[test]
fn refusal_headers_survive_a_cut_body_and_signout_preserves_the_confirmed_prefix() {
    for status in [429, 401] {
        let h = home();
        let stub = Stub::start(Faults::default());
        let proxy = FaultProxy::start(
            &stub.url,
            6,
            Reply {
                cut: true,
                retry_after: 600,
                ..Reply::new(status, "refused")
            },
        );
        let mut session = open(&h, &proxy.url);
        let input = orders((1..=10).map(|n| trade("20260109", n as f64)).collect());
        let plan = session.plan_add(&input, None).unwrap();
        let error = session.apply_add(plan).unwrap_err();
        assert_eq!(
            error.code(),
            if status == 429 {
                "refused"
            } else {
                "signed_out"
            }
        );
        assert_eq!(
            session.write_progress(),
            WriteProgressSnapshot {
                attempted: 6,
                confirmed: 1
            }
        );
        assert_eq!(writes(&stub), 5);
        assert!(proxy.requests().last().unwrap().starts_with("POST "));
        if status == 429 {
            assert!(error.to_string().contains("10 minutes"));
            assert_eq!(
                session.plan_add(&input, None).err().unwrap().code(),
                "resting"
            );
        } else {
            drop(session);
            let mut signed_back_in = open(&h, &stub.url);
            let plan = signed_back_in.plan_add(&input, None).unwrap();
            assert_eq!(plan.already_there_trades, 5);
            assert_eq!(plan.trades.len(), 5);
        }
    }
}
