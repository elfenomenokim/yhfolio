//! Basic comparison is read-only. Only the menu can offer a separate cash entry.
use crate::{
    csv,
    entry::{self, Dialogue, Lang},
    output::Out,
    say,
};
use rust_decimal::Decimal;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use yhfolio::{Added, Balance, Portfolio, Quote, Result, Session};

// Compare confirmed entries only. Never project a balance or mix listing units.
pub fn unexplained_cash(
    before: Option<(f64, &str)>,
    after: &Portfolio,
    added: &Added,
    quotes: &BTreeMap<String, Quote>,
) -> Option<Decimal> {
    let (opening, currency) = before?;
    if added.trades.is_empty()
        || after.cash_performance.as_deref() != Some("AUTO")
        || after.cash_currency()? != currency
    {
        return None;
    }
    let number = |n: f64| Decimal::from_str_exact(&n.to_string()).ok();
    let mut expected = number(opening)?;
    for row in &added.trades {
        let trade = &row.trade;
        if quotes.get(&trade.symbol)?.currency.as_deref()? != currency {
            return None;
        }
        let gross = number(trade.quantity)?.checked_mul(number(trade.price)?)?;
        let net = match trade.kind.as_str() {
            "BUY" => -gross,
            "SELL" => gross,
            _ => return None,
        };
        expected = expected
            .checked_add(net)?
            .checked_sub(number(trade.commission.unwrap_or_default())?)?;
    }
    for row in &added.cash {
        if row.currency != currency {
            return None;
        }
        let amount = number(row.amount)?;
        expected = expected.checked_add(match row.kind.as_str() {
            "DEPOSIT" | "INCOME" => amount,
            "WITHDRAWAL" | "FEE" => -amount,
            _ => return None,
        })?;
    }
    number(after.cash?)?.checked_sub(expected)
}

#[derive(Default)]
struct Snapshot {
    shares: BTreeMap<String, Decimal>,
    cash: Option<Decimal>,
}

fn decimal(text: &str) -> Option<Decimal> {
    Decimal::from_str_exact(&entry::decimal_input(text)?).ok()
}

fn from_csv(path: &Path) -> Result<Snapshot> {
    let bytes = std::fs::read(path).map_err(|e| {
        format!(
            "Can't read {} ({e}). Check the path and close it in Excel, then try again.",
            path.display()
        )
    })?;
    let mut records = csv::records(&bytes);
    let (line, header) = records
        .next()
        .ok_or("Broker CSV is empty. Use the header symbol,shares,cash.")?;
    let header = header.map_err(|e| format!("Broker CSV line {line}: {e}"))?;
    if !header
        .iter()
        .map(|h| h.trim())
        .eq(["symbol", "shares", "cash"])
    {
        return Err(format!("Broker CSV line {line}: use the header symbol,shares,cash.").into());
    }
    let mut found = Snapshot::default();
    for (line, row) in records {
        let parse = || -> std::result::Result<(), &'static str> {
            let row = row?;
            let [symbol, shares, cash] = row.as_slice() else {
                return Err("use three columns");
            };
            let (symbol, shares, cash) = (symbol.trim(), shares.trim(), cash.trim());
            if symbol.is_empty() && shares.is_empty() && cash.is_empty() {
                return Ok(());
            }
            if symbol.is_empty() && shares.is_empty() {
                if found.cash.is_some() {
                    return Err("give cash once, on its own row");
                }
                found.cash = Some(
                    decimal(cash).ok_or("enter cash as a decimal, with no thousands separator")?,
                );
            } else if csv::valid_symbol(symbol) && cash.is_empty() {
                let shares = decimal(shares).ok_or("enter the share count, including 0 if sold")?;
                if found
                    .shares
                    .insert(symbol.to_ascii_uppercase(), shares)
                    .is_some()
                {
                    return Err("list each symbol once");
                }
            } else {
                return Err("use symbol and shares for a holding, or just cash for the cash row");
            }
            Ok(())
        };
        parse().map_err(|e| format!("Broker CSV line {line}: {e}. Fix the row and try again."))?;
    }
    Ok(found)
}

pub fn show_summed(balance: &Balance, lang: Lang) {
    if !balance.summed_from_trades.is_empty() {
        let symbols = balance
            .summed_from_trades
            .iter()
            .map(|s| s.escape_debug().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "{}: {symbols}",
            lang.text(
                "No current quantity from Yahoo. Using trade totals for",
                "야후에 현재 수량이 없어 거래 내역을 합산한 종목",
            )
        );
    }
}

fn ask(bal: &Balance, lang: Lang) -> Result<Snapshot> {
    let mut prompt = Dialogue::new(std::io::stdin().lock(), std::io::stdout(), lang);
    let currency = bal
        .portfolio
        .cash_currency()
        .unwrap_or(lang.text("portfolio currency", "포트폴리오 통화"));
    match lang {
        Lang::En => println!(
            "Enter balances for {:?} from your broker. Enter 0 for anything sold out.",
            bal.portfolio.name
        ),
        Lang::Ko => println!(
            "{:?}에 해당하는 증권사 내역을 입력해 주세요. 지금 보유하지 않는 종목은 0을 입력하세요.",
            bal.portfolio.name
        ),
    }
    let reason = lang.text(
        "Use a decimal point, e.g. 1,234.56.",
        "소수점은 마침표로 입력해 주세요. 예: 1,234.56",
    );
    let shares = bal
        .shares
        .keys()
        .map(|symbol| {
            let label = match lang {
                Lang::En => format!("Broker quantity for {}", symbol.escape_debug()),
                Lang::Ko => format!("증권사의 {} 보유 수량", symbol.escape_debug()),
            };
            Ok((symbol.clone(), prompt.ask(&label, None, decimal, reason)?))
        })
        .collect::<Result<_>>()?;
    let cash = bal
        .cash
        .map(|_| {
            let label = match lang {
                Lang::En => format!("Broker cash balance ({currency}, not buying power)"),
                Lang::Ko => format!("증권사 현금 잔액 ({currency}, 주문 가능 금액 아님)"),
            };
            prompt.ask(&label, None, decimal, reason)
        })
        .transpose()?;
    Ok(Snapshot { shares, cash })
}

fn adjust(
    session: &mut Session,
    balance: &Balance,
    kind: &str,
    amount: Decimal,
    currency: &str,
    lang: Lang,
) -> Result<()> {
    let value = amount.to_string().parse::<f64>()?;
    if decimal(&value.to_string()) != Some(amount) {
        println!(
            "{}",
            lang.text(
                "The exact difference cannot be recorded. Check the broker amount.",
                "차액을 정확히 기록할 수 없습니다. 증권사 잔액을 다시 확인하세요.",
            )
        );
        return Ok(());
    }
    let cash = yhfolio::Cash {
        kind: kind.into(),
        amount: value,
        currency: currency.into(),
        date: entry::today(),
        note: lang.text("Cash adjustment", "잔액 조정").into(),
    };
    println!(
        "{}: {}  {} {} · {}: {:?}",
        lang.text("Preview", "미리보기"),
        lang.day(&cash.date),
        lang.kind(kind),
        entry::money(value, currency),
        lang.text("Note", "메모"),
        cash.note
    );
    let mut prompt = Dialogue::new(std::io::stdin().lock(), std::io::stdout(), lang);
    if !prompt.yes_no(lang.text(
        "Save this cash adjustment in Yahoo?",
        "야후에 이 잔액 조정을 기록할까요?",
    ))? {
        println!("{}", lang.finished(0));
        return Ok(());
    }
    lang.saving();
    let plan = session.plan_cash_adjustment(balance, cash)?;
    let saved = session.apply_add(plan)?;
    println!("{}", lang.finished(saved.cash.len()));
    if let Some(after) = saved.cash_read_back {
        lang.show_saved_cash(&after);
        let expected = balance.cash.map(|n| {
            if kind == "INCOME" {
                n + amount
            } else {
                n - amount
            }
        });
        if after.cash.and_then(|n| decimal(&n.to_string())) != expected {
            println!("{}", lang.text(
                "The entry was saved, but cash still differs. Check Yahoo before recording anything else.",
                "조정 내역은 저장됐지만 잔액이 다릅니다. 다시 입력하지 말고 야후에서 확인하세요.",
            ));
        }
    }
    Ok(())
}

struct Shares {
    symbol: String,
    yahoo: Decimal,
    broker: Option<Decimal>,
}

pub fn run(
    session: &mut Session,
    portfolio: &str,
    file: Option<&Path>,
    out: &mut Out,
    lang: Lang,
    menu: bool,
) -> Result<()> {
    let snapshot = file.map(from_csv).transpose()?;
    let balance = session.balance(portfolio)?;
    let mut snapshot = snapshot.map_or_else(|| ask(&balance, lang), Ok)?;
    if balance.cash.is_some() && snapshot.cash.is_none() {
        return Err("Add a cash row to the broker CSV: two commas followed by the cash amount in the portfolio's currency.".into());
    }
    if balance.cash.is_none() {
        snapshot.cash = None;
    }
    let all: BTreeSet<_> = balance
        .shares
        .keys()
        .chain(snapshot.shares.keys())
        .collect();
    let symbols = all.len();
    let differences: Vec<_> = all
        .into_iter()
        .filter_map(|symbol| {
            let yahoo = balance.shares.get(symbol).copied().unwrap_or_default();
            let broker = snapshot.shares.get(symbol).copied();
            (Some(yahoo) != broker).then(|| Shares {
                symbol: symbol.clone(),
                yahoo,
                broker,
            })
        })
        .collect();
    let t = |en, ko| lang.text(en, ko);
    let currency = balance
        .portfolio
        .cash_currency()
        .unwrap_or(t("portfolio currency", "포트폴리오 통화"));
    say!(
        out,
        "{}: {:?} ({currency})",
        t("Portfolio", "포트폴리오"),
        balance.portfolio.name
    );
    if balance.shares.is_empty() && snapshot.shares.is_empty() {
        say!(
            out,
            "{}",
            t(
                "No held symbols to compare.",
                "대조할 보유 종목이 없습니다."
            )
        );
    } else {
        let matched = symbols - differences.len();
        say!(
            out,
            "{}",
            match lang {
                Lang::En => format!("Matching symbols: {matched} of {symbols}."),
                Lang::Ko => format!("수량 일치: {matched}/{symbols}종목."),
            }
        );
    }
    if !out.json {
        show_summed(&balance, lang);
    }
    for row in &differences {
        let symbol = row.symbol.escape_debug();
        let yahoo = row.yahoo.normalize();
        let line = match (row.broker, lang) {
            (Some(broker), Lang::En) => {
                let gap = yahoo - broker;
                let unit = if gap.abs() == Decimal::ONE {
                    "share"
                } else {
                    "shares"
                };
                format!(
                    "{symbol}: Yahoo {yahoo}, broker {}. Yahoo has {} {} {unit}.",
                    broker.normalize(),
                    gap.abs().normalize(),
                    if gap.is_sign_negative() {
                        "fewer"
                    } else {
                        "more"
                    }
                )
            }
            (Some(broker), Lang::Ko) => format!(
                "{symbol}: 야후 {yahoo}주, 증권사 {}주. 야후가 {}주 {}.",
                broker.normalize(),
                (yahoo - broker).abs().normalize(),
                if yahoo < broker {
                    "적습니다"
                } else {
                    "많습니다"
                }
            ),
            (None, Lang::En) => format!("{symbol}: Yahoo {yahoo} shares; broker not supplied."),
            (None, Lang::Ko) => format!("{symbol}: 야후 {yahoo}주, 증권사 수량 미입력."),
        };
        say!(out, "{line}");
    }
    let cash_difference = balance
        .cash
        .zip(snapshot.cash)
        .map(|(yahoo, broker)| yahoo - broker);
    let amount = |value| entry::balance_amount(value, currency);
    match (balance.cash, snapshot.cash, cash_difference, lang) {
        (Some(yahoo), Some(_), Some(diff), _) if diff.is_zero() => say!(
            out,
            "{}: {} {currency}.",
            t("Cash matches", "현금 일치"),
            amount(yahoo)
        ),
        (Some(yahoo), Some(broker), Some(diff), _) => {
            let yahoo = amount(yahoo);
            let broker = amount(broker);
            let gap = amount(diff.abs());
            let gap = if decimal(&gap).is_some_and(|n| n.is_zero()) {
                diff.abs().normalize().to_string()
            } else {
                gap
            };
            say!(
                out,
                "{}",
                match lang {
                    Lang::En => format!(
                        "Cash: Yahoo {yahoo} {currency}, broker {broker} {currency}. Yahoo has {gap} {currency} {}.",
                        if diff.is_sign_negative() {
                            "less"
                        } else {
                            "more"
                        }
                    ),
                    Lang::Ko => format!(
                        "현금: 야후 {yahoo} {currency}, 증권사 {broker} {currency}. 야후가 {gap} {currency} {}.",
                        if diff.is_sign_negative() {
                            "적습니다"
                        } else {
                            "많습니다"
                        }
                    ),
                }
            );
        }
        _ => say!(
            out,
            "{}",
            t(
                "Yahoo does not show a cash balance for this portfolio.",
                "야후에 이 포트폴리오의 현금 잔액이 표시되지 않습니다."
            )
        ),
    }
    if !balance.portfolio.is_watchlist() {
        say!(
            out,
            "{}",
            lang.cash_mode(balance.portfolio.cash_performance.as_deref())
        );
    }
    if !differences.is_empty() {
        say!(
            out,
            "{}",
            t(
                "Correct the share counts first, then compare again.",
                "보유 수량부터 맞춘 뒤 다시 대조하세요."
            )
        );
    } else if let Some(diff) = cash_difference.filter(|n| !n.is_zero()) {
        say!(
            out,
            "{}",
            t(
                "Check fees, taxes and settlement dates before changing your records.",
                "현금은 수수료, 세금, 반영 시점 때문에 다를 수 있습니다. 수정 전에 증권사 내역을 확인하세요."
            )
        );
        if !balance.portfolio.is_watchlist() && csv::valid_currency(currency) {
            let kind = if diff.is_sign_positive() {
                "WITHDRAWAL"
            } else {
                "INCOME"
            };
            if menu {
                return adjust(session, &balance, kind, diff.abs(), currency, lang);
            }
            let amount = diff.abs().normalize();
            let amount = if currency == "USD" && amount.scale() <= 2 {
                format!("{amount:.2}")
            } else {
                amount.to_string()
            };
            say!(
                out,
                "{}",
                match lang {
                    Lang::En => format!(
                        "If you still need an adjustment, add one CSV row: {kind} {amount} {currency}, note \"Cash adjustment\"."
                    ),
                    Lang::Ko => format!(
                        "확인 후에도 잔액을 맞춰야 한다면 CSV에 {kind} {amount} {currency} 한 건을 넣고 메모에 ‘잔액 조정’이라고 적으세요."
                    ),
                }
            );
        }
    }
    say!(
        out,
        "{}",
        t(
            "Comparison only. Nothing was changed.",
            "대조만 했습니다. 저장된 내역은 바뀌지 않았습니다."
        )
    );
    out.data("portfolio", &balance.portfolio);
    let number = |value: Option<Decimal>| value.map(|n| n.normalize().to_string());
    let differences: Vec<_> = differences
        .into_iter()
        .map(|d| {
            serde_json::json!({
                "symbol": d.symbol, "yahoo": number(Some(d.yahoo)), "broker": number(d.broker),
            })
        })
        .collect();
    out.data("comparison", serde_json::json!({"share_differences":differences,"yahoo_cash":number(balance.cash),"broker_cash":number(snapshot.cash),"cash_difference":number(cash_difference)}));
    Ok(())
}
