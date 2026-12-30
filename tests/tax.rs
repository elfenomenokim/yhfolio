//! The Korean estimate on made-up trades and rates; nothing reads the network.
#[allow(dead_code)]
#[path = "../src/returns.rs"]
mod returns;
mod support;
#[allow(dead_code)]
#[path = "../src/tax.rs"]
mod tax;

use chrono::NaiveDate;
use returns::{Market, Series, Trade};
use tax::*;

fn day(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn series(currency: &str, closes: &[(&str, f64)]) -> Series {
    Series {
        currency: currency.into(),
        close: closes.iter().map(|(d, c)| (day(d), *c)).collect(),
        ..Series::default()
    }
}

/// 1,000 won in March 2025, 1,200 won from May 2026. The days are those before settlement.
fn market(extra: Vec<(&str, Series)>) -> Market {
    let mut won = vec![("2025-03-04", 1000.0)];
    let days = [
        "2025-03-05",
        "2025-04-02",
        "2026-05-05",
        "2026-06-02",
        "2026-12-28",
        "2026-12-30",
    ];
    won.extend(days.iter().map(|d| {
        (
            *d,
            if d.starts_with("2025") {
                1000.0
            } else {
                1200.0
            },
        )
    }));
    let mut market: Market = extra.into_iter().map(|(s, v)| (s.to_owned(), v)).collect();
    market.insert("KRW=X".into(), series("KRW", &won));
    for symbol in ["FERN", "MOSS"] {
        market
            .entry(symbol.into())
            .or_insert_with(|| series("USD", &[]));
    }
    market
}

fn trade(date: &str, kind: &str, symbol: &str, shares: f64, price: f64) -> Trade {
    Trade::new(
        Some(date),
        Some(kind),
        Some(symbol),
        Some(shares),
        Some(price),
        None,
    )
    .unwrap()
}

fn input(accounts: Vec<(&str, Vec<Trade>)>) -> Input {
    Input {
        year: 2026,
        accounts: accounts
            .into_iter()
            .map(|(name, trades)| Account {
                name: name.into(),
                trades,
            })
            .collect(),
        other_gain: 0,
        unreadable: vec![],
    }
}

fn totals(report: &Report) -> Totals {
    report.first_in_first_out.expect("an estimate")
}

/// Bought 10 at $100 in 2025 (1,000 won), sold in May 2026 (1,200 won).
fn round_trip(sale_price: f64) -> Vec<Trade> {
    vec![
        trade("20250303", "BUY", "FERN", 10.0, 100.0),
        trade("20260504", "SELL", "FERN", 10.0, sale_price),
    ]
}

#[test]
fn a_gain_below_the_deduction() {
    let report = estimate(&input(vec![("A", round_trip(150.0))]), &market(vec![]));
    assert!(report.missing.is_empty(), "{:?}", report.missing);
    // 10 x 150 x 1,200 - 10 x 100 x 1,000
    assert_eq!(totals(&report).net_gain, 800_000);
    assert_eq!(totals(&report).deduction_unused, 1_700_000);
    assert_eq!(totals(&report).tax, 0);
    assert!(!report.methods_differ());
}

#[test]
fn the_rate_of_the_earlier_year_makes_a_gain_at_a_flat_price() {
    let report = estimate(&input(vec![("A", round_trip(100.0))]), &market(vec![]));
    assert_eq!(totals(&report).net_gain, 200_000);
}

#[test]
fn a_net_loss_leaves_the_whole_deduction() {
    let report = estimate(&input(vec![("A", round_trip(50.0))]), &market(vec![]));
    let found = totals(&report);
    assert_eq!(found.net_gain, -400_000);
    assert_eq!(
        (found.deduction_used, found.deduction_unused),
        (0, DEDUCTION)
    );
    assert_eq!((found.taxable, found.tax), (0, 0));
}

#[test]
fn two_accounts_share_one_deduction_and_net() {
    let big = vec![
        trade("20250303", "BUY", "FERN", 100.0, 100.0),
        trade("20260504", "SELL", "FERN", 100.0, 150.0),
    ];
    let losing = vec![
        trade("20250303", "BUY", "MOSS", 10.0, 100.0),
        trade("20260504", "SELL", "MOSS", 10.0, 50.0),
    ];
    let mut both = input(vec![("A", big), ("B", losing)]);
    let report = estimate(&both, &market(vec![]));
    let found = totals(&report);
    assert_eq!(found.net_gain, 8_000_000 - 400_000);
    assert_eq!(found.taxable, 5_100_000);
    assert_eq!(
        (found.income_tax, found.local_tax, found.tax),
        (1_020_000, 102_000, 1_122_000)
    );
    both.other_gain = -5_100_000;
    let less = totals(&estimate(&both, &market(vec![])));
    assert_eq!((less.taxable, less.tax), (0, 0));
}

#[test]
fn first_in_first_out_and_the_moving_average_differ() {
    let trades = vec![
        trade("20250303", "BUY", "FERN", 10.0, 100.0),
        trade("20250401", "BUY", "FERN", 10.0, 300.0),
        trade("20260504", "SELL", "FERN", 10.0, 400.0),
    ];
    let report = estimate(&input(vec![("A", trades)]), &market(vec![]));
    assert!(report.methods_differ());
    let sale = &report.sales[0];
    assert_eq!(sale.proceeds, 4_800_000);
    assert_eq!((sale.fifo_cost, sale.average_cost), (1_000_000, 2_000_000));
    assert_eq!(totals(&report).tax, 286_000);
    assert_eq!(report.moving_average.unwrap().tax, 66_000);
    let text = report.lines().join("\n");
    assert!(
        text.contains("first in first out") && text.contains("moving average"),
        "{text}"
    );
    println!("{text}");
}

#[test]
fn commissions_come_off_at_their_own_rate() {
    let mut trades = round_trip(150.0);
    (trades[0].fee, trades[1].fee) = (2.0, 3.0);
    let report = estimate(&input(vec![("A", trades)]), &market(vec![]));
    assert_eq!(report.sales[0].fifo_fees, 2_000 + 3_600);
    assert_eq!(totals(&report).net_gain, 800_000 - 5_600);
}

#[test]
fn korean_shares_are_left_out_and_named() {
    let mut trades = round_trip(150.0);
    trades.push(trade("20250303", "BUY", "005930.KS", 10.0, 60_000.0));
    trades.push(trade("20260504", "SELL", "005930.KS", 10.0, 90_000.0));
    let given = input(vec![("A", trades)]);
    let report = estimate(&given, &market(vec![]));
    assert_eq!(report.left_out, ["005930.KS (listed in Korea)"]);
    assert_eq!(totals(&report).net_gain, 800_000);
    let mut asked = Vec::new();
    let found: Result<Market, ()> = given.market(|symbol| {
        asked.push(symbol.to_owned());
        Ok(Some(series("USD", &[])))
    });
    assert!(found.is_ok());
    assert_eq!(asked, ["FERN", "KRW=X"]);
}

#[test]
fn the_settlement_day_decides_the_year() {
    // The US settles the next day and Korea the working day after that.
    assert_eq!(
        settlement("FERN", day("2026-12-29"), None),
        day("2026-12-31")
    );
    assert_eq!(
        settlement("FERN", day("2026-12-30"), None),
        day("2027-01-04")
    );
    // Before 28 May 2024 it took a day longer; Tokyo settles the second day.
    assert_eq!(
        settlement("FERN", day("2024-05-24"), None),
        day("2024-05-29")
    );
    assert_eq!(
        settlement("7203.T", day("2026-12-28"), None),
        day("2026-12-30")
    );
    let trades = vec![
        trade("20250303", "BUY", "FERN", 20.0, 100.0),
        trade("20261229", "SELL", "FERN", 10.0, 150.0),
        trade("20261230", "SELL", "FERN", 10.0, 900.0),
    ];
    let report = estimate(&input(vec![("A", trades)]), &market(vec![]));
    assert_eq!(totals(&report).net_gain, 800_000);
    assert_eq!(
        report.settles_next_year,
        ["A: FERN sold 2026-12-30 settles 2027-01-04"]
    );
}

#[test]
fn an_exchange_holiday_in_the_history_delays_settlement() {
    // 4 May 2026 traded, 5 May missing, 6 May traded.
    let history = series(
        "USD",
        &[
            ("2026-05-01", 1.0),
            ("2026-05-04", 1.0),
            ("2026-05-06", 1.0),
        ],
    );
    assert_eq!(
        settlement("FERN", day("2026-05-04"), Some(&history)),
        day("2026-05-07")
    );
    assert_eq!(
        settlement("FERN", day("2026-05-04"), None),
        day("2026-05-06")
    );
}

#[test]
fn a_split_between_buy_and_sale_keeps_the_cost() {
    let split = Series {
        splits: vec![(day("2025-06-10"), 4.0)],
        ..series("USD", &[("2025-03-03", 101.0), ("2026-05-04", 150.0)])
    };
    let trades = vec![
        trade("20250303", "BUY", "FERN", 10.0, 400.0),
        trade("20260504", "SELL", "FERN", 40.0, 150.0),
    ];
    let report = estimate(&input(vec![("A", trades)]), &market(vec![("FERN", split)]));
    assert!(report.missing.is_empty(), "{:?}", report.missing);
    assert_eq!(totals(&report).net_gain, 40 * 150 * 1200 - 10 * 400 * 1000);
}

#[test]
fn a_sale_without_its_buy_gives_no_number() {
    let trades = vec![trade("20260504", "SELL", "FERN", 1.0, 100.0)];
    let report = estimate(&input(vec![("A", trades)]), &market(vec![]));
    assert!(report.first_in_first_out.is_none() && report.moving_average.is_none());
    assert!(report.missing[0].contains("A: FERN: the sale of 2026-05-04"));
}

#[test]
fn the_country_is_the_persons_to_name() {
    assert!(korea_only(Some("KR")).is_ok());
    for other in [None, Some("us")] {
        assert_eq!(
            korea_only(other).unwrap_err(),
            "this estimate is for Korea only: add --country kr"
        );
    }
    assert_eq!(Totals::new(3_500_009).tax, 220_000);
}

#[test]
fn sample_output() {
    let trades = vec![
        trade("20250303", "BUY", "FERN", 100.0, 100.0),
        trade("20260504", "SELL", "FERN", 60.0, 150.0),
        trade("20250303", "BUY", "005930.KS", 10.0, 60_000.0),
    ];
    let other = vec![
        trade("20250303", "BUY", "MOSS", 10.0, 100.0),
        trade("20260504", "SELL", "MOSS", 10.0, 50.0),
    ];
    let report = estimate(&input(vec![("A", trades), ("B", other)]), &market(vec![]));
    println!("{}", report.lines().join("\n"));
}

fn flat_won(mut market: Market) -> Market {
    let mut won = series("KRW", &[]);
    let mut date = day("2025-01-01");
    while date <= day("2025-12-30") {
        won.close.insert(date, 1000.0);
        date = date.succ_opt().unwrap();
    }
    market.insert("KRW=X".into(), won);
    market
}

/// Review case: a spin-off listed as a split made 7,470,000 won of gain into 10,000,000.
#[test]
fn a_spin_off_listed_as_a_split_adds_no_shares() {
    let spun = Series {
        splits: vec![(day("2025-04-02"), 1.253)],
        ..series("USD", &[("2025-01-03", 100.0), ("2025-06-02", 200.0)])
    };
    let trades = vec![
        trade("20250103", "BUY", "FERN", 100.0, 125.3),
        trade("20250602", "SELL", "FERN", 100.0, 200.0),
    ];
    let market = flat_won(market(vec![("FERN", spun)]));
    let report = estimate(
        &Input {
            year: 2025,
            ..input(vec![("A", trades)])
        },
        &market,
    );
    assert_eq!(totals(&report).net_gain, 7_470_000);
    assert_eq!(totals(&report).tax, 1_093_400);
    assert!(
        report.notes.iter().any(|n| n.contains("1.253 for 1")),
        "{:?}",
        report.notes
    );
}

/// Review case: an ETN was counted without a word and BTC-EUR was taxed as a share.
#[test]
fn crypto_in_any_currency_is_out_and_doubtful_products_are_named() {
    let listing = |name: &str, kind: &str| Series {
        name: name.into(),
        kind: kind.into(),
        ..series("USD", &[])
    };
    let market = flat_won(market(vec![
        (
            "FNGU",
            listing("MicroSectors FANG+ Index 3X Leveraged ETNs", "ETF"),
        ),
        ("GOLD1", listing("SPDR Gold Shares", "ETF")),
        ("PLAIN", listing("Vanguard Total Stock Market ETF", "ETF")),
        ("ODDCOIN", listing("Odd Coin", "CRYPTOCURRENCY")),
    ]));
    let mut trades = Vec::new();
    for symbol in ["FNGU", "GOLD1", "PLAIN", "ODDCOIN", "BTC-EUR", "ETH-GBP"] {
        trades.push(trade("20250103", "BUY", symbol, 10.0, 50.0));
        trades.push(trade("20250602", "SELL", symbol, 10.0, 150.0));
    }
    let report = estimate(
        &Input {
            year: 2025,
            ..input(vec![("A", trades)])
        },
        &market,
    );
    let sold: Vec<&str> = report.sales.iter().map(|r| r.symbol.as_str()).collect();
    assert_eq!(sold, ["FNGU", "GOLD1", "PLAIN"]);
    assert_eq!(totals(&report).net_gain, 3 * 1_000_000);
    assert_eq!(
        report.left_out,
        ["BTC-EUR", "ETH-GBP", "ODDCOIN"].map(|s| format!("{s} (a crypto-asset)"))
    );
    assert_eq!(report.ask_broker, ["FNGU (ETN)"]);
    assert!(report.sold_funds);
    let lines = report.lines().join("\n");
    assert!(lines.contains("ask your broker: FNGU (ETN)"), "{lines}");
    assert!(
        report
            .assumptions
            .contains("gift from family are not recognised")
    );
}

/// Yahoo calls FNGU "MicroSectors FANG+ 3X Leveraged", with no "ETN"; and a line naming every
/// ordinary fund helps nobody.
#[test]
fn an_etn_is_named_when_yahoo_cuts_the_word_off_and_ordinary_funds_are_not() {
    let fund = |name: &str| Series {
        name: name.into(),
        kind: "ETF".into(),
        ..series("USD", &[])
    };
    let market = flat_won(market(vec![
        ("FNGU", fund("MicroSectors FANG+ 3X Leveraged")),
        ("SPY", fund("State Street SPDR S&P 500 ETF Trust")),
        ("QQQ", fund("Invesco QQQ Trust")),
        ("PLAIN", series("USD", &[])),
    ]));
    let sold = |symbols: &[&str]| {
        let mut trades = Vec::new();
        for symbol in symbols {
            trades.push(trade("20250103", "BUY", symbol, 10.0, 50.0));
            trades.push(trade("20250602", "SELL", symbol, 10.0, 150.0));
        }
        let asked = Input {
            year: 2025,
            ..input(vec![("A", trades)])
        };
        estimate(&asked, &market)
    };
    let report = sold(&["FNGU", "SPY", "QQQ"]);
    assert_eq!(report.ask_broker, ["FNGU (ETN)"]);
    let lines = report.lines().join("\n");
    assert_eq!(lines.matches(OTHER_FUNDS).count(), 1, "{lines}");
    assert!(
        !lines.contains("SPY (") && !lines.contains("QQQ ("),
        "{lines}"
    );
    let report = sold(&["PLAIN"]);
    assert!(report.ask_broker.is_empty() && !report.sold_funds);
    assert!(!report.lines().join("\n").contains(OTHER_FUNDS));
}

/// End to end: the command's own text printed no ETN line at all.
#[test]
fn the_command_prints_the_etn_line_in_both_languages() {
    use support::market::{Data, chart, fund, portfolio};
    let mut data = Data {
        portfolios: vec![portfolio("p_41", "USD", 0.0, &[])],
        ..Data::default()
    };
    for symbol in ["FNGU", "KRW=X"] {
        data.charts
            .insert(symbol.into(), chart(symbol, 1_000.0, 0.0, 900));
    }
    let chart = data.charts.get_mut("FNGU").unwrap();
    fund(chart, "MicroSectors FANG+ 3X Leveraged", None);
    let home = support::Home::with_sample();
    let stub = support::Stub::market_data(data);
    let today = chrono::Utc::now().date_naive();
    let row = |id: &str, kind: &str, ago: u64| {
        let date = (today - chrono::Days::new(ago))
            .format("%Y%m%d")
            .to_string();
        let row = serde_json::json!({"id": id, "positionId": "p1", "symbol": "FNGU",
            "type": kind, "date": date, "quantity": 1, "pricePerShare": 1_000});
        ("p_41".to_owned(), row)
    };
    stub.set_trades(vec![row("t1", "BUY", 100), row("t2", "SELL", 40)]);
    let year = chrono::Datelike::year(&(today - chrono::Days::new(38))).to_string();
    for (lang, wanted) in [
        ("en", "ask your broker: FNGU (ETN)"),
        ("ko", "증권사에 확인하세요: FNGU (ETN)"),
    ] {
        let args = ["tax", "p_41", "--year", &year, "--country", "kr"];
        let out = home
            .command(env!("CARGO_BIN_EXE_yhfolio"), &stub.url, &args)
            .env("YHFOLIO_LANG", lang)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && text.contains(wanted), "{text}");
    }
}
