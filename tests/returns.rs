//! Returns from made-up trades and prices; nothing reads the network. The reference rates were
//! worked out apart from this crate (bisection on actual/365, as a spreadsheet's XIRR), and the
//! last one is the example in Excel's own XIRR help.
#[allow(dead_code)]
#[path = "../src/returns.rs"]
mod returns;
mod support;

use chrono::NaiveDate;
use returns::*;
use serde_json::json;

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn series(currency: &str, closes: &[(&str, f64)]) -> Series {
    let close: std::collections::BTreeMap<_, _> =
        closes.iter().map(|(d, c)| (day(d), *c)).collect();
    Series {
        currency: currency.into(),
        adjusted: close.clone(),
        close,
        ..Series::default()
    }
}

fn trade(date: &str, kind: &str, symbol: &str, shares: f64, price: f64, fee: f64) -> Trade {
    Trade::new(
        Some(date),
        Some(kind),
        Some(symbol),
        Some(shares),
        Some(price),
        Some(fee),
    )
    .unwrap()
}

fn input(currency: &str, trades: Vec<Trade>) -> Input {
    Input {
        currency: currency.into(),
        trades,
        cash: vec![],
        balance: None,
        trades_move_cash: false,
        today: day("2026-12-30"),
        year: None,
        unreadable: vec![],
        benchmark: None,
        tracks: Default::default(),
    }
}

/// An index that rises from 100 to 121 and is flat between its listed days.
fn spy() -> Series {
    let mut days = Vec::new();
    let mut date = day("2024-01-01");
    while date <= day("2026-12-30") {
        let price = if date < day("2026-12-30") {
            100.0
        } else {
            121.0
        };
        days.push((date, price));
        date = date.succ_opt().unwrap();
    }
    let close: std::collections::BTreeMap<_, _> = days.into_iter().collect();
    Series {
        currency: "USD".into(),
        adjusted: close.clone(),
        close,
        ..Series::default()
    }
}

fn market(pairs: Vec<(&str, Series)>) -> Market {
    let mut market: Market = pairs.into_iter().map(|(s, v)| (s.to_owned(), v)).collect();
    market.insert("SPY".into(), spy());
    market
}

/// Within 0.01 of a percentage point.
#[track_caller]
fn near(found: Option<f64>, reference: f64) {
    let found = found.expect("a rate");
    assert!(
        (found - reference).abs() < 0.0001,
        "{found} is not {reference}"
    );
}

#[track_caller]
fn amount(found: Option<f64>, expected: f64) {
    let found = found.expect("an amount");
    assert!(
        (found - expected).abs() < 0.005,
        "{found} is not {expected}"
    );
}

fn fern(splits: Vec<(&str, f64)>, dividends: Vec<(&str, f64)>, closes: &[(&str, f64)]) -> Series {
    Series {
        splits: splits.into_iter().map(|(d, r)| (day(d), r)).collect(),
        dividends: dividends.into_iter().map(|(d, a)| (day(d), a)).collect(),
        ..series("USD", closes)
    }
}

fn gain_case() -> (Input, Market) {
    let trades = vec![
        trade("20240301", "BUY", "FERN", 10.0, 100.0, 1.0),
        trade("20240916", "BUY", "FERN", 5.0, 120.0, 1.0),
        trade("20250602", "SELL", "FERN", 6.0, 150.0, 2.0),
    ];
    let prices = fern(
        vec![],
        vec![("2025-03-10", 0.5)],
        &[
            ("2024-03-01", 101.0),
            ("2024-09-16", 119.0),
            ("2024-12-31", 110.0),
            ("2025-06-02", 149.0),
            ("2025-12-31", 140.0),
            ("2026-12-30", 130.0),
        ],
    );
    (input("USD", trades), market(vec![("FERN", prices)]))
}

#[test]
fn a_gain_with_dividends_and_its_years() {
    let (input, market) = gain_case();
    let report = report(&input, &market);
    assert!(report.missing.is_empty(), "{:?}", report.missing);
    let total = report.since_first_trade.unwrap();
    near(total.rate, 0.145880);
    assert!(total.yearly);
    // 9 shares at 130, 900 + 7.5 taken out, 1,602 put in.
    amount(total.gain, 1170.0 + 898.0 + 7.5 - 1602.0);
    let years: Vec<_> = report.years.iter().map(|y| y.label.as_str()).collect();
    assert_eq!(years, ["2024", "2025", "2026"]);
    // 2024: nothing to open with, 15 shares at 110 at its end.
    amount(report.years[0].gain, 1650.0 - 1602.0);
    assert!(!report.years[0].yearly);
    // 2025 opens with those 15 shares and ends with 9 at 140.
    amount(Some(report.years[1].start_value), 1650.0);
    amount(report.years[1].gain, 1260.0 + 905.5 - 1650.0);
    amount(report.years[2].gain, 9.0 * (130.0 - 140.0));
    near(report.years[2].rate, 130.0 / 140.0 - 1.0);
}

#[test]
fn a_loss_with_a_fee_entry_beside_the_index() {
    let trades = vec![trade("20250115", "BUY", "FERN", 100.0, 50.0, 0.0)];
    let mut input = input("USD", trades);
    input.cash = vec![Cash::new(Some("20250701"), Some("FEE"), Some(25.0), "USD").unwrap()];
    let prices = fern(
        vec![],
        vec![],
        &[
            ("2025-01-15", 50.0),
            ("2025-12-31", 45.0),
            ("2026-12-30", 37.0),
        ],
    );
    let report = report(&input, &market(vec![("FERN", prices)]));
    let total = report.since_first_trade.unwrap();
    near(total.rate, -0.145009);
    amount(total.gain, 3700.0 - 5025.0);
    // 5,025 into an index that went from 100 to 121.
    let index = total.index.unwrap();
    amount(Some(index.end_value), 5025.0 * 1.21);
    amount(Some(index.difference), 3700.0 - 5025.0 * 1.21);
}

fn split_case(first: Trade) -> Report {
    let trades = vec![
        first,
        trade("20250801", "BUY", "FERN", 8.0, 105.0, 0.0),
        trade("20260302", "SELL", "FERN", 20.0, 130.0, 0.0),
    ];
    // Closes are adjusted for the 4:1 split of June 2025, as Yahoo gives them.
    let prices = fern(
        vec![("2025-06-10", 4.0)],
        vec![],
        &[
            ("2025-02-03", 101.0),
            ("2025-08-01", 104.0),
            ("2025-12-31", 120.0),
            ("2026-03-02", 131.0),
            ("2026-12-30", 140.0),
        ],
    );
    report(&input("USD", trades), &market(vec![("FERN", prices)]))
}

#[test]
fn a_split_in_the_middle_of_the_year() {
    // Recorded as traded: 10 at 400, which Yahoo leaves alone.
    let as_traded = split_case(trade("20250203", "BUY", "FERN", 10.0, 400.0, 0.0));
    // Rewritten by the person on today's basis.
    let rewritten = split_case(trade("20250203", "BUY", "FERN", 40.0, 100.0, 0.0));
    for report in [&as_traded, &rewritten] {
        assert!(report.missing.is_empty(), "{:?}", report.missing);
        let total = report.since_first_trade.as_ref().unwrap();
        near(total.rate, 0.223939);
        amount(Some(total.end_value), 28.0 * 140.0);
        amount(Some(report.years[0].end_value), 48.0 * 120.0);
    }
    assert!(
        as_traded
            .notes
            .iter()
            .any(|n| n.contains("counted in today's shares: 1"))
    );
    assert!(!rewritten.notes.iter().any(|n| n.contains("split")));
}

#[test]
fn a_won_portfolio_holding_a_dollar_share() {
    let trades = vec![trade("20250401", "BUY", "FERN", 10.0, 200.0, 0.0)];
    let prices = fern(
        vec![],
        vec![("2025-10-01", 2.0)],
        &[
            ("2025-04-01", 200.0),
            ("2025-12-31", 205.0),
            ("2026-12-30", 210.0),
        ],
    );
    let won = series(
        "KRW",
        &[
            ("2025-04-01", 1400.0),
            ("2025-10-01", 1350.0),
            ("2025-12-31", 1340.0),
            ("2026-12-30", 1300.0),
        ],
    );
    let input = input("KRW", trades);
    let report = report(&input, &market(vec![("FERN", prices), ("KRW=X", won)]));
    assert!(report.missing.is_empty(), "{:?}", report.missing);
    near(report.since_first_trade.unwrap().rate, -0.008876);
}

#[test]
fn the_same_flows_as_excels_example() {
    let flows = [
        (day("2008-01-01"), -10_000.0),
        (day("2008-03-01"), 2_750.0),
        (day("2008-10-30"), 4_250.0),
        (day("2009-02-15"), 3_250.0),
        (day("2009-04-01"), 2_750.0),
    ];
    near(xirr(&flows).ok(), 0.373362535);
}

#[test]
fn under_a_year_the_return_is_over_the_period() {
    let trades = vec![trade("20261001", "BUY", "FERN", 10.0, 100.0, 0.0)];
    let prices = fern(
        vec![],
        vec![],
        &[("2026-10-01", 100.0), ("2026-12-30", 110.0)],
    );
    let report = report(&input("USD", trades), &market(vec![("FERN", prices)]));
    let total = report.since_first_trade.unwrap();
    assert!(!total.yearly);
    near(total.rate, 0.10);
    let text = report.years[0].rate.unwrap();
    near(Some(text), 0.10);
}

#[test]
fn an_index_that_could_not_have_paid_the_sale_says_so() {
    let trades = vec![
        trade("20250203", "BUY", "FERN", 1.0, 100.0, 0.0),
        trade("20250303", "SELL", "FERN", 1.0, 150.0, 0.0),
    ];
    let prices = fern(
        vec![],
        vec![],
        &[("2025-02-03", 100.0), ("2025-03-03", 150.0)],
    );
    let report = report(&input("USD", trades), &market(vec![("FERN", prices)]));
    let text = report.lines().join("\n");
    assert!(
        text.contains("could not have paid all you took out"),
        "{text}"
    );
}

#[test]
fn delisted_boundaries_use_only_recent_trades_and_name_each_estimate_once() {
    let trades = vec![
        trade("20241215", "BUY", "GONE", 2.0, 100.0, 0.0),
        trade("20250106", "BUY", "GONE", 1.0, 120.0, 0.0),
        trade("20251201", "SELL", "GONE", 1.0, 130.0, 0.0),
        trade("20260115", "SELL", "GONE", 2.0, 140.0, 0.0),
    ];
    let out = report(&input("USD", trades), &market(vec![]));
    assert_eq!(out.years[0].end_value, 240.0, "{out:?}");
    assert_eq!(out.years[1].start_value, 240.0);
    assert_eq!(out.years[1].end_value, 280.0);
    assert!(out.years[0].rate.is_some() && out.years[1].rate.is_some());
    let notes: Vec<_> = out.notes.iter().filter(|n| n.contains("GONE")).collect();
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[0].contains("2024-12-31 estimated from the 2025-01-06 trade at 120 USD"));
    assert!(notes[1].contains("2025-12-31 estimated from the 2026-01-15 trade at 140 USD"));
    let distant = report(
        &input(
            "USD",
            vec![trade("20240901", "BUY", "GONE", 2.0, 100.0, 0.0)],
        ),
        &market(vec![]),
    );
    assert!(distant.years[0].rate.is_none());
    assert!(
        distant.years[0]
            .missing
            .iter()
            .any(|n| n.contains("2024-12-31"))
    );
}

#[test]
fn what_is_missing_is_named_and_no_number_given() {
    // A sale larger than the recorded shares.
    let trades = vec![
        trade("20250203", "BUY", "FERN", 1.0, 100.0, 0.0),
        trade("20250303", "SELL", "FERN", 2.0, 100.0, 0.0),
    ];
    let prices = || {
        fern(
            vec![],
            vec![],
            &[("2025-02-03", 100.0), ("2026-12-30", 100.0)],
        )
    };
    let oversold = report(&input("USD", trades), &market(vec![("FERN", prices())]));
    assert!(oversold.since_first_trade.is_none() && oversold.years.is_empty());
    assert!(oversold.missing[0].contains("larger than the shares recorded"));

    // A held share without a price.
    let trades = vec![trade("20250203", "BUY", "GONE", 1.0, 100.0, 0.0)];
    let unpriced = report(&input("USD", trades), &market(vec![]));
    let total = unpriced.since_first_trade.unwrap();
    assert!(total.rate.is_none() && total.gain.is_none());
    assert!(total.missing[0].contains("no price for GONE"));

    // A row without a price, and flows that only go one way.
    let why = Trade::new(
        Some("20250203"),
        Some("BUY"),
        Some("FERN"),
        Some(1.0),
        None,
        None,
    );
    assert_eq!(why.unwrap_err(), "the trade FERN of 20250203 has no price");
    let out = [(day("2025-01-01"), -1.0), (day("2026-01-01"), -1.0)];
    assert_eq!(xirr(&out), Err(NoRate::OneWay));
    // -1, +5, -6 has no rate; -1, +2.3, -1.32 has two (10% and 20%).
    let flows = |a, b, c| {
        [
            (day("2025-01-01"), a),
            (day("2026-01-01"), b),
            (day("2027-01-01"), c),
        ]
    };
    assert_eq!(xirr(&flows(-1.0, 5.0, -6.5)), Err(NoRate::NoRoot));
    assert_eq!(xirr(&flows(-1.0, 2.3, -1.32)), Err(NoRate::SeveralRoots));
}

#[test]
fn idle_cash_counts_when_deposits_explain_the_buys() {
    let (mut input, market) = gain_case();
    input.cash = vec![Cash::new(Some("20240201"), Some("DEPOSIT"), Some(2000.0), "USD").unwrap()];
    // 2,000 - 1,602 + 7.5 + 898.
    input.balance = Some((1303.5, "USD".into()));
    input.trades_move_cash = true;
    let counted = report(&input, &market).with_cash.unwrap();
    assert_eq!(counted.label, "with idle cash");
    amount(counted.gain, 1170.0 + 1303.5 - 2000.0);
    let flows = [(day("2024-02-01"), -2000.0), (day("2026-12-30"), 2473.5)];
    near(counted.rate, xirr(&flows).unwrap());

    input.trades_move_cash = false;
    let left = report(&input, &market);
    assert!(left.with_cash.is_none());
    assert!(
        left.notes
            .iter()
            .any(|n| n.contains("trades do not move the cash"))
    );

    input.trades_move_cash = true;
    input.cash[0].amount = 500.0;
    let short = report(&input, &market);
    assert!(short.with_cash.is_none());
    assert!(
        short
            .notes
            .iter()
            .any(|n| n.contains("do not cover the buys"))
    );
}

#[test]
fn one_year_alone_and_a_korean_portfolio_against_kodex() {
    let (mut one, market_one) = gain_case();
    one.year = Some(2025);
    let report_one = report(&one, &market_one);
    assert!(report_one.since_first_trade.is_none());
    assert_eq!(report_one.years.len(), 1);
    one.year = Some(2019);
    assert_eq!(
        report(&one, &market_one).missing,
        ["nothing was held or traded in 2019"]
    );

    let korean = input(
        "KRW",
        vec![trade("20250203", "BUY", "005930.KS", 10.0, 60_000.0, 0.0)],
    );
    assert_eq!(korean.indexes(), ["069500.KS"]);
    let mut asked = Vec::new();
    let found: Result<Market, ()> = korean.market(|symbol| {
        asked.push(symbol.to_owned());
        Ok(Some(series("KRW", &[])))
    });
    assert!(found.is_ok());
    assert_eq!(asked, ["005930.KS", "069500.KS"]);
}

#[test]
fn a_chart_answer_becomes_a_series() {
    // Yahoo stamps a summer day of an exchange rate 23:00 UTC the day before.
    let summer = day("2026-07-01")
        .and_hms_opt(23, 0, 0)
        .unwrap()
        .and_utc()
        .timestamp();
    let doc = json!({"chart": {"result": [{
        "meta": {"currency": "KRW", "exchangeTimezoneName": "Europe/London", "gmtoffset": 0},
        "timestamp": [summer, summer + 86_400],
        "indicators": {"quote": [{"close": [1380.5, null]}]},
        "events": {"splits": {"1": {"date": summer, "numerator": 4, "denominator": 1}},
                   "dividends": {"1": {"date": summer, "amount": 0.25}}},
    }]}});
    let series = Series::from_chart(&doc).unwrap();
    assert_eq!(series.close.len(), 1);
    assert_eq!(series.adjusted[&day("2026-07-02")], 1380.5);
    assert_eq!(series.splits, [(day("2026-07-02"), 4.0)]);
    assert_eq!(series.dividends, [(day("2026-07-02"), 0.25)]);
    assert!(Series::from_chart(&json!(null)).is_err());
}

#[test]
fn sample_output() {
    let (mut input, market) = gain_case();
    input.cash = vec![Cash::new(Some("20240201"), Some("DEPOSIT"), Some(2000.0), "USD").unwrap()];
    input.balance = Some((1303.5, "USD".into()));
    input.trades_move_cash = true;
    println!("{}", report(&input, &market).lines().join("\n"));
    assert_eq!(money(-1_234_567.891, "USD"), "-1,234,567.89");
    assert_eq!(money(-0.001, "USD"), "0.00");
}

/// Closes of 100 on every day, in the chart's own terms, with the day's low and high.
fn steady(range: (f64, f64), splits: Vec<(&str, f64)>) -> Series {
    let mut series = Series {
        currency: "USD".into(),
        splits: splits.into_iter().map(|(d, r)| (day(d), r)).collect(),
        ..Series::default()
    };
    let mut date = day("2023-01-01");
    while date <= day("2026-12-30") {
        series.close.insert(date, 100.0);
        series.adjusted.insert(date, 100.0);
        series.range.insert(date, range);
        date = date.succ_opt().unwrap();
    }
    series
}

/// Review case: a 1.05 split and a restated open row bought above the close became 18.9 shares.
#[test]
fn a_ratio_near_one_leaves_the_recorded_shares() {
    let series = steady((99.0, 105.0), vec![("2025-06-02", 1.05)]);
    let market = market(vec![("FERN", series)]);
    let found = restate(
        &[trade("20250102", "BUY", "FERN", 18.0, 103.7, 0.0)],
        &market,
    );
    assert_eq!((found.rows[0].quantity, found.rows[0].price), (18.0, 103.7));
    assert_eq!(found.kept, [("FERN".to_owned(), day("2025-06-02"), 1.05)]);
    let note = kept_note(&found.kept).unwrap();
    assert!(note.contains("FERN 2025-06-02 (1.05 for 1)"), "{note}");
}

#[test]
fn a_ratio_inside_the_days_range_is_decided_by_the_other_rows() {
    let series = steady((80.0, 130.0), vec![("2025-06-02", 1.25)]);
    let market = market(vec![("FERN", series)]);
    // 110 is a price of the day both as traded at 1.25 and as recorded.
    let open = trade("20250102", "BUY", "FERN", 10.0, 110.0, 0.0);
    let alone = restate(std::slice::from_ref(&open), &market);
    assert_eq!(alone.rows[0].quantity, 10.0);
    assert_eq!(alone.kept, [("FERN".to_owned(), day("2025-06-02"), 1.25)]);
    // 140 is one only before the split, so the holding's rows are on that basis.
    let telling = trade("20250103", "BUY", "FERN", 4.0, 140.0, 0.0);
    let together = restate(&[open, telling], &market);
    assert_eq!(together.rows[0].quantity, 12.5);
    assert_eq!(together.rows[1].quantity, 5.0);
    assert!(together.kept.is_empty(), "{:?}", together.kept);
}

/// Review case: a spin-off Yahoo lists as a 1253:1000 split multiplied the shares held.
#[test]
fn a_spin_off_changes_no_share_count_and_keeps_the_old_value() {
    let mut series = steady((99.0, 101.0), vec![("2024-04-02", 1.253)]);
    series.dividends = vec![(day("2023-03-01"), 1.0)];
    let trades = vec![trade("20230103", "BUY", "FERN", 100.0, 125.3, 0.0)];
    let mut input = input("USD", trades.clone());
    let market = market(vec![("FERN", series)]);
    assert_eq!(restate(&trades, &market).rows[0].quantity, 100.0);
    input.year = Some(2023);
    let report = report(&input, &market);
    // Before the spin-off each share was worth what was paid, and so was its dividend.
    amount(Some(report.years[0].end_value), 12_530.0);
    amount(Some(report.years[0].taken_out), 125.3);
    assert!(
        report.notes.iter().any(|n| n.contains("1.253 for 1")),
        "{:?}",
        report.notes
    );
}

fn gone(bought: &str) -> Input {
    let trades = vec![
        trade(bought, "BUY", "GONE", 100.0, 50.0, 0.0),
        trade("20250303", "SELL", "GONE", 100.0, 5.0, 0.0),
    ];
    Input {
        today: day("2026-06-30"),
        ..input("USD", trades)
    }
}

/// Review case: years valued off an old trade price printed plain 0.00% and -100.00%.
#[test]
fn a_year_valued_from_a_trade_price_says_estimate_in_its_row() {
    let report = report(&gone("20241115"), &market(vec![]));
    assert!(
        report.years[..2].iter().all(|y| y.estimate),
        "{:?}",
        report.years
    );
    assert!(!report.since_first_trade.as_ref().unwrap().estimate);
    let lines = report.lines();
    for year in ["2024  (", "2025  ("] {
        let at = lines.iter().position(|l| l.starts_with(year)).unwrap();
        assert!(lines[at].contains("estimate"), "{}", lines[at]);
        assert!(lines[at + 1].ends_with("(estimate)"), "{}", lines[at + 1]);
    }
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["years"][0]["estimate"], true);
    assert_eq!(json["since_first_trade"]["estimate"], false);
}

#[test]
fn a_trade_price_older_than_sixty_days_gives_no_figure() {
    let report = report(&gone("20240915"), &market(vec![]));
    let year = &report.years[0];
    assert_eq!((year.gain, year.rate, year.estimate), (None, None, false));
}

/// Two S&P and Nasdaq funds listed in Korea, in a won portfolio; a dollar costs 1,000 won until
/// the last day and 1,100 then.
fn us_funds_in_won() -> (Input, Market) {
    let trades = vec![
        trade("20250102", "BUY", "379800.KS", 10.0, 10_000.0, 0.0),
        trade("20250102", "BUY", "379810.KS", 10.0, 20_000.0, 0.0),
    ];
    let mut input = input("KRW", trades);
    for symbol in ["379800.KS", "379810.KS"] {
        input.tracks.insert(symbol.into(), Region::Us);
    }
    let mut won = Series {
        currency: "KRW".into(),
        ..Series::default()
    };
    let mut date = day("2025-01-01");
    while date <= day("2026-12-30") {
        let rate = if date < day("2026-12-30") {
            1_000.0
        } else {
            1_100.0
        };
        won.close.insert(date, rate);
        date = date.succ_opt().unwrap();
    }
    let flat = |price: f64| {
        series(
            "KRW",
            &[
                ("2025-01-02", price),
                ("2025-12-31", price),
                ("2026-12-30", price),
            ],
        )
    };
    let market = market(vec![
        ("379800.KS", flat(10_000.0)),
        ("379810.KS", flat(20_000.0)),
        ("069500.KS", flat(30_000.0)),
        ("KRW=X", won),
    ]);
    (input, market)
}

/// The owner's case: US funds listed in Korea were held against KODEX 200.
#[test]
fn money_in_us_funds_listed_in_korea_is_held_against_the_sp500_in_won() {
    let (input, market) = us_funds_in_won();
    assert_eq!(input.indexes(), ["SPY"]);
    let report = report(&input, &market);
    assert_eq!(
        (report.index_symbol.as_str(), report.index_why),
        ("SPY", Why::Us)
    );
    // 300,000 won bought 3 units of 100 dollars at 1,000; they are 121 dollars at 1,100.
    let since = report.since_first_trade.as_ref().unwrap();
    amount(since.index.as_ref().map(|v| v.end_value), 399_300.0);
    let lines = report.lines().join("\n");
    assert!(
        lines.contains("Compared with the S&P 500 with dividends (SPY), in KRW at each day's KRW=X: more than half of the money put into stocks tracks the US market. --benchmark chooses another."),
        "{lines}"
    );
}

#[test]
fn the_benchmark_follows_the_person_then_most_of_the_money() {
    let (mut input, market) = us_funds_in_won();
    input.benchmark = Some("069500.KS".into());
    assert_eq!(input.indexes(), ["069500.KS"]);
    let chosen = report(&input, &market);
    assert_eq!(chosen.index_why, Why::Chosen);
    assert!(chosen.lines().join("\n").contains("KODEX 200"));

    // Nothing known of what they track: the Korean listings decide, as before.
    let (mut input, market) = us_funds_in_won();
    input.tracks.clear();
    let listed = report(&input, &market);
    assert_eq!(
        (listed.index_symbol.as_str(), listed.index_why),
        ("069500.KS", Why::Korea)
    );

    // Two thirds of the money is in the fund that stays Korean.
    let (mut input, market) = us_funds_in_won();
    input.tracks.insert("379810.KS".into(), Region::Korea);
    assert_eq!(input.indexes(), ["069500.KS", "SPY"]);
    assert_eq!(report(&input, &market).index_why, Why::Korea);

    // Gold or bonds do not vote, however much money they took.
    input.tracks.insert("379810.KS".into(), Region::NotStock);
    assert_eq!(report(&input, &market).index_why, Why::Us);
}

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

/// End to end on the loopback stand-in: the command classifies the funds as `risk` does.
#[test]
fn the_command_compares_korean_listed_us_funds_with_the_sp500() {
    use support::market::{Data, chart, portfolio};
    let held = ["379800.KS", "379810.KS"];
    let mut data = Data {
        portfolios: vec![portfolio(
            "p_41",
            "KRW",
            0.0,
            &[(held[0], 10.0), (held[1], 10.0)],
        )],
        ..Data::default()
    };
    for symbol in ["379800.KS", "379810.KS", "069500.KS", "SPY", "QQQ", "KRW=X"] {
        data.charts
            .insert(symbol.into(), chart(symbol, 1_000.0, 0.5, 900));
    }
    let home = support::Home::with_sample();
    let stub = support::Stub::market_data(data);
    let bought = (chrono::Utc::now().date_naive() - chrono::Days::new(400))
        .format("%Y%m%d")
        .to_string();
    stub.set_trades(
        held.iter()
            .enumerate()
            .map(|(n, symbol)| {
                let row = json!({"id": format!("t{n}"), "positionId": format!("p{n}"), "symbol": symbol,
                    "type": "BUY", "date": bought, "quantity": 10, "pricePerShare": 1_000});
                ("p_41".to_owned(), row)
            })
            .collect(),
    );
    let run = |args: &[&str], lang: &str| {
        let out = home
            .command(BIN, &stub.url, args)
            .env("YHFOLIO_LANG", lang)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let text = run(&["returns", "p_41"], "en");
    assert!(
        text.contains("Compared with the S&P 500 with dividends (SPY), in KRW at each day's KRW=X"),
        "{text}"
    );
    let text = run(&["returns", "p_41"], "ko");
    assert!(
        text.contains("비교 기준: S&P 500 (SPY, 배당 포함), 매일 KRW=X 환율로 KRW 환산"),
        "{text}"
    );
    let text = run(&["returns", "p_41", "--benchmark", "069500.ks"], "en");
    assert!(
        text.contains("Compared with KODEX 200 (069500.KS, adjusted closes): you chose it."),
        "{text}"
    );
}
