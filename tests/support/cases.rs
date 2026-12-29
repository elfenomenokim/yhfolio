//! Every command of the tool against the stub, as one list for the text and the --json tests.
use super::{Faults, Home};

const BROKER: &str = r#"{"cash": 43.24, "shares": {"FERN": 25}, "unpaid": [{"symbol": "FERN", "ex_date": "20261223"}]}"#;
const BROKER_ODD: &str = r#"{"cash": 730, "shares": {"FERN": 22, "MOSS": 6}, "unpaid": [{"symbol": "XYZ", "ex_date": "20261201"}]}"#;
const ORDERS: &str = r#"{"portfolio": "p_41", "trades": [
  {"type": "BUY", "symbol": "FERN", "date": "20261201", "quantity": 7, "price": 9.75},
  {"type": "SELL", "symbol": "MOSS", "date": "20261228", "quantity": 1, "price": 12.75},
  {"type": "BUY", "symbol": "FERN", "date": "20261228", "quantity": 3, "price": 9.5},
  {"type": "BUY", "symbol": "NEW", "date": "20261228", "quantity": 2, "price": 10.5, "commission": 0.02, "note": "first"}],
  "cash": [{"type": "DEPOSIT", "date": "20261221", "amount": 85, "currency": "USD", "note": ""}],
  "expect": {"FERN": 28, "MOSS": 5}}"#;
const WITHDRAW: &str = r#"{"portfolio": "p_41", "cash": [{"type": "WITHDRAWAL", "date": "20261222", "amount": 3100, "currency": "USD"}]}"#;
const DIFFERS: &str = r#"{"portfolio": "p_41", "trades": [{"type": "BUY", "symbol": "FERN", "date": "20261228", "quantity": 3, "price": 9.5}], "expect": {"FERN": 999}}"#;

pub struct Case {
    pub name: &'static str,
    pub faults: fn() -> Faults,
    /// Commands run one after another in one home against one stub.
    pub runs: &'static [&'static str],
}

fn none() -> Faults {
    Faults::default()
}

const fn case(name: &'static str, runs: &'static [&'static str]) -> Case {
    Case {
        name,
        faults: none,
        runs,
    }
}

pub fn cases() -> Vec<Case> {
    let faulty = |name, faults, runs| Case { name, faults, runs };
    vec![
        case("list", &["list"]),
        case("show", &["show p_41", "show p_57"]),
        case(
            "tx",
            &[
                "tx p_41",
                "tx p_41 --cash",
                "tx p_41 --symbol FERN --limit 1",
            ],
        ),
        case(
            "dividends",
            &["dividends p_41", "dividends p_57", "dividends p_41"],
        ),
        faulty(
            "dividends_unreadable",
            || Faults {
                bad_chart: Some("MOSS"),
                ..Faults::default()
            },
            &[
                "dividends p_41",
                "check p_41 --broker b.json --adjust",
                "check p_41 --broker b.json --adjust --apply",
            ],
        ),
        case(
            "check_preview",
            &[
                "check p_41 --broker b.json",
                "check p_41 --broker b.json --adjust",
                "check p_41 --broker odd.json --adjust",
            ],
        ),
        case(
            "check_apply_taxes",
            &[
                "check p_41 --broker b.json --apply",
                "check p_41 --broker b.json --apply",
            ],
        ),
        case(
            "check_apply_adjust",
            &[
                "check p_41 --broker b.json --adjust --apply",
                "check p_41 --broker b.json --adjust",
            ],
        ),
        case(
            "check_refuses_adjust",
            &["check p_41 --broker odd.json --adjust --apply"],
        ),
        case("check_no_settings", &["check p_57 --broker b.json"]),
        case(
            "views",
            &[
                "views",
                "set-view Wide price,shares",
                "set-view Wide price,shares --id view_1",
                "delete-view view_1",
                "delete-view default",
            ],
        ),
        case(
            "views_apply",
            &[
                "set-view Wide price,shares --apply",
                "set-view Narrow price --id view_1 --apply",
                "delete-view view_1 --apply",
                "views",
            ],
        ),
        case(
            "order",
            &[
                "order p_41 MOSS",
                "order p_41 MOSS --apply",
                "order p_41 NOPE",
            ],
        ),
        case(
            "order_portfolios",
            &[
                "order-portfolios p_68 p_41",
                "order-portfolios p_68 p_41 --apply",
                "list",
            ],
        ),
        case("export", &["export all.json"]),
        case(
            "add_preview",
            &[
                "add orders.json",
                "add orders.json --limit 1",
                "add withdraw.json",
                "add differs.json",
            ],
        ),
        case(
            "add_apply",
            &[
                "add orders.json --limit 1 --apply",
                "add orders.json --apply",
                "add orders.json --apply",
            ],
        ),
        case("add_withdraw_apply", &["add withdraw.json --apply"]),
        case("add_differs", &["add differs.json --apply"]),
        faulty(
            "add_not_read_back",
            || Faults {
                ignore_changes: true,
                ..Faults::default()
            },
            &["add differs.json --apply", "add withdraw.json --apply"],
        ),
        faulty(
            "add_no_answer",
            || Faults {
                drop_changes: true,
                ..Faults::default()
            },
            &["add differs.json --apply"],
        ),
        case(
            "delete",
            &[
                "delete p_41 t2",
                "delete p_41 c2",
                "delete p_41 nope",
                "delete p_41 t2 --apply",
                "delete p_41 c2 --apply",
            ],
        ),
        case(
            "edit",
            &[
                "edit p_41 t1 --price 9.625",
                "edit p_41 c2 --quantity 2300 --note big",
                "edit p_41 t1 --quantity 0",
                "edit p_41 nope --price 1",
                "edit p_41 t1 --price 9.625 --apply",
                "edit p_41 c2 --type INCOME --apply",
            ],
        ),
        faulty(
            "edit_not_read_back",
            || Faults {
                ignore_changes: true,
                ..Faults::default()
            },
            &[
                "edit p_41 t1 --price 9.625 --apply",
                "delete p_41 t2 --apply",
            ],
        ),
        case(
            "symbols",
            &[
                "add-symbol p_41 MOSS",
                "add-symbol p_41 SEED",
                "add-symbol p_41 SEED --apply",
                "remove-symbol p_41 SEED",
                "remove-symbol p_41 SEED --apply",
                "remove-symbol p_41 FERN",
                "remove-symbol p_41 NOPE",
            ],
        ),
        case(
            "move",
            &[
                "move p_41 p_57 MOSS",
                "move p_41 p_57 MOSS --apply",
                "move p_41 p_57 MOSS",
            ],
        ),
        case(
            "set",
            &[
                "set p_41 --name Main --in-total false",
                "set p_41 --cash-performance false",
                "set p_41 --name Main --in-total false --cash-performance false --apply",
                "set p_41",
            ],
        ),
        faulty(
            "set_not_read_back",
            || Faults {
                ignore_changes: true,
                ..Faults::default()
            },
            &["set p_41 --name Main --apply"],
        ),
        case(
            "create",
            &[
                "create Orchard",
                "create Fresh --currency KRW",
                "create Fresh --currency KRW --apply",
                "create-test one",
                "create-test one --apply",
            ],
        ),
        case(
            "drop_test",
            &[
                "drop-test p_41",
                "drop-test p_68",
                "drop-test p_68 --apply", // Has a cash row even though its balance is zero.
                "create-test scratch --apply",
                "drop-test p_n1",
                "drop-test p_n1 --apply",
                "drop-test p_n1",
            ],
        ),
        case("no_session", &["--profile nobody list"]),
        case("no_portfolio", &["show p_93", "tx p_93 --cash"]),
        faulty(
            "refused",
            || Faults {
                status: Some(429),
                ..Faults::default()
            },
            &["list", "list"],
        ),
        faulty(
            "signed_out",
            || Faults {
                status: Some(401),
                ..Faults::default()
            },
            &["list"],
        ),
        faulty(
            "server_error",
            || Faults {
                status: Some(500),
                ..Faults::default()
            },
            &["list"],
        ),
    ]
}

/// The input files the cases name.
pub fn files(home: &Home) {
    home.put("b.json", BROKER);
    home.put("odd.json", BROKER_ODD);
    home.put("orders.json", ORDERS);
    home.put("withdraw.json", WITHDRAW);
    home.put("differs.json", DIFFERS);
}
