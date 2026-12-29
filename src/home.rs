//! The terminal-only front door. Menu actions call the same plans and read-backs as the CLI.
use crate::{
    compare, csv,
    entry::{self, Dialogue, Lang},
    output::Out,
};
use std::io::{StdinLock, Stdout};
use yhfolio::{
    Config, Error, Fields, LoginFailure, Paths, Portfolio, Result, Session, Transaction,
};

type Terminal<'a> = Dialogue<StdinLock<'a>, Stdout>;

pub fn run(
    paths: &Paths,
    config: &Config,
    name: &str,
    stub: Option<&str>,
    out: &mut Out,
    lang: Lang,
) -> Result<()> {
    let t = |en, ko| lang.text(en, ko);
    let connect = || -> Result<(Session, Vec<Portfolio>)> {
        let mut session = Session::open_at(paths, config, name, stub)?;
        let list = entry::portfolios(&mut session)?;
        Ok((session, list))
    };
    let stdin = std::io::stdin();
    let mut ask = Dialogue::new(stdin.lock(), std::io::stdout(), lang);
    let (mut session, mut portfolios) = match connect() {
        Ok(open) => open,
        Err(Error::NoSession(_) | Error::SignedOut(_)) => {
            println!(
                "{}",
                t(
                    "Sign in to Yahoo Finance to see your portfolios.",
                    "포트폴리오를 보려면 야후 파이낸스에 로그인하세요."
                )
            );
            if !ask.yes_no(t("Sign in now", "지금 로그인할까요?"))? {
                return Ok(());
            }
            crate::sign_in(
                paths,
                config,
                name,
                None,
                None,
                yhfolio::DEFAULT_WAIT_SECONDS,
                false,
                out,
                lang,
            )?;
            connect()?
        }
        Err(error) => return Err(error),
    };
    let interrupt = crate::interrupt::Interrupt::install(lang, false, "home", name, None)?;
    interrupt.attach(&mut session);
    println!(
        "{}",
        t(
            "Enter keeps the choice in brackets. Type /cancel to go back.",
            "Enter를 누르면 대괄호 안의 값을 씁니다. 돌아가려면 /cancel을 입력하세요."
        )
    );
    if portfolios.is_empty() {
        println!(
            "{}",
            t(
                "No portfolios yet. Name your first one, or press Enter to exit.",
                "아직 포트폴리오가 없습니다. 첫 포트폴리오 이름을 입력하세요. Enter만 누르면 종료합니다."
            )
        );
        let Some(p) = create(&mut session, &mut ask, &portfolios)? else {
            return Ok(());
        };
        portfolios.push(p);
    }
    let mut showed_correction_hint = false;
    loop {
        interrupt.next_action();
        print!("\nyhfolio");
        if let [p] = portfolios.as_slice() {
            print!(" · {:?} ({})", p.name, p.currency.as_deref().unwrap_or("?"));
            if p.is_watchlist() {
                print!(" · {}", t("watch list", "관심 목록"));
            }
        }
        println!(
            "{}",
            t(
                "\n  1. Add trades\n  2. Review, correct or delete an entry\n  3. Compare with your broker\n  4. See holdings\n  5. Create a portfolio\n  6. Record a deposit or withdrawal\n  0. Exit",
                "\n  1. 거래 기록하기\n  2. 최근 내역 확인·수정·삭제\n  3. 증권사와 대조\n  4. 보유 종목 보기\n  5. 포트폴리오 만들기\n  6. 입출금 기록하기\n  0. 종료",
            )
        );
        let choice = ask.ask(
            t("Choose a number", "메뉴 번호"),
            Some(("0", "0")),
            |text| match text.to_ascii_lowercase().as_str() {
                "0" | "exit" | "quit" | "종료" => Some(0),
                "1" | "add" | "add trades" | "거래" | "거래 기록하기" => Some(1),
                "2"
                | "review"
                | "review, correct or delete an entry"
                | "최근 내역"
                | "최근 내역 확인·수정·삭제"
                | "수정"
                | "삭제"
                | "correct"
                | "delete" => Some(2),
                "3" | "compare" | "compare with your broker" | "대조" | "증권사와 대조" => {
                    Some(3)
                }
                "4" | "holdings" | "see holdings" | "보유 종목" | "보유 종목 보기" => {
                    Some(4)
                }
                "5" | "create" | "create a portfolio" | "포트폴리오 만들기" => Some(5),
                "6"
                | "record a deposit or withdrawal"
                | "deposit"
                | "withdraw"
                | "withdrawal"
                | "입출금"
                | "입출금 기록하기"
                | "입금"
                | "출금" => Some(6),
                _ => None,
            },
            t(
                "Choose one of the numbers above.",
                "위 목록에서 번호를 골라 주세요.",
            ),
        )?;
        if choice == 0 {
            return Ok(());
        }
        let action = if choice == 5 {
            create(&mut session, &mut ask, &portfolios).map(|made| {
                if let Some(p) = made {
                    portfolios.push(p);
                    entry::sort_portfolios(&mut portfolios);
                }
            })
        } else {
            let portfolio = match portfolios.as_slice() {
                [only] => only,
                _ => match ask.pick(&portfolios) {
                    Err(Error::Cancelled) => continue,
                    other => other?,
                },
            };
            match choice {
                6 if portfolio.is_watchlist() => {
                    println!(
                        "{}",
                        t(
                            "Choose a portfolio, not a watch list, for cash entries.",
                            "입출금은 관심 목록이 아닌 포트폴리오에 기록하세요."
                        )
                    );
                    Ok(())
                }
                1 | 6 => entry::guided_in(&mut session, portfolio, &mut ask, out, choice == 6),
                2 => review(&mut session, portfolio, &mut ask),
                3 => {
                    drop(ask);
                    let result = compare::run(&mut session, &portfolio.id, None, out, lang, true);
                    ask = Dialogue::new(stdin.lock(), std::io::stdout(), lang);
                    result
                }
                4 => holdings(&mut session, portfolio, &mut ask),
                _ => unreachable!(),
            }
        };
        match action {
            Err(Error::Cancelled) => {
                println!("{}", t("Nothing was saved.", "저장하지 않았습니다."))
            }
            Err(error) => {
                out.progress(
                    session.write_progress(),
                    lang,
                    if choice == 2 { "review" } else { "add" },
                );
                if error.ends_the_session() || matches!(error, Error::NoSession(_)) {
                    return Err(error);
                }
                match lang {
                    Lang::Ko => eprintln!("yhfolio: {}", error_ko(&error)),
                    Lang::En => eprintln!("yhfolio: {error}"),
                }
            }
            Ok(()) => {
                if !showed_correction_hint
                    && matches!(choice, 1 | 3 | 6)
                    && session.write_progress().confirmed > 0
                {
                    println!(
                        "{}",
                        t(
                            "To correct this entry, choose 2 in the menu.",
                            "방금 저장한 내역을 고치려면 메뉴에서 2번을 고르세요."
                        )
                    );
                    showed_correction_hint = true;
                }
            }
        }
    }
}

fn create(
    session: &mut Session,
    ask: &mut Terminal<'_>,
    portfolios: &[Portfolio],
) -> Result<Option<Portfolio>> {
    let lang = ask.language();
    let t = |en, ko| lang.text(en, ko);
    let name = loop {
        let name = ask.ask(
            t("New portfolio name", "새 포트폴리오 이름"),
            None,
            |text| {
                (!text.chars().any(char::is_control) && (!text.is_empty() || portfolios.is_empty()))
                    .then(|| text.to_owned())
            },
            t(
                "Enter a name, such as My investments.",
                "이름을 입력해 주세요. 예: 내 투자 기록",
            ),
        )?;
        if name.is_empty() {
            return Ok(None);
        }
        if !portfolios.iter().any(|p| p.name == name) {
            break name;
        }
        println!(
            "{}",
            t(
                "That name is taken. Try another.",
                "이미 있는 이름입니다. 다른 이름을 입력하세요."
            )
        );
    };
    let currency = ask.ask(
        t(
            "Currency for totals and cash (e.g. EUR, JPY, USD)",
            "평가액과 현금 잔액을 표시할 통화 (원화 KRW, 달러 USD 등)",
        ),
        None,
        |text| {
            let code = text.to_ascii_uppercase();
            csv::valid_currency(&code).then_some(code)
        },
        t(
            "Enter the three letters of the currency your portfolio uses.",
            "포트폴리오에서 쓸 통화의 영문 코드 세 글자를 입력해 주세요.",
        ),
    )?;
    println!(
        "{}",
        t(
            "This choice affects only the balance shown in Yahoo, not your brokerage account.",
            "야후에 표시되는 잔액만 달라집니다. 증권사 계좌에는 영향이 없습니다."
        )
    );
    let auto = ask.yes_no(t(
        "Should trades change the cash balance?",
        "매매에 따라 현금 잔액도 바뀌게 할까요?",
    ))?;
    let plan = session.plan_create_with_cash(&name, &currency, auto)?;
    match lang {
        Lang::En => println!("New portfolio: {name:?} ({currency})"),
        Lang::Ko => println!("새 포트폴리오: {name:?} ({currency})"),
    }
    println!(
        "{}",
        lang.cash_mode(Some(if auto { "AUTO" } else { "OFF" }))
    );
    if !ask.yes_no(t("Create it in Yahoo?", "야후에 만들까요?"))? {
        println!("{}", lang.finished(0));
        return Ok(None);
    }
    lang.saving();
    let p = session.apply_create(plan)?;
    match lang {
        Lang::En => println!("Confirmed in Yahoo: {:?} created.", p.name),
        Lang::Ko => println!("야후에 {:?} 포트폴리오를 만들었습니다.", p.name),
    }
    Ok(Some(p))
}

fn holdings(session: &mut Session, portfolio: &Portfolio, ask: &mut Terminal<'_>) -> Result<()> {
    let lang = ask.language();
    let t = |en, ko| lang.text(en, ko);
    let balance = session.balance(&portfolio.id)?;
    match lang {
        Lang::En => println!(
            "Holdings in {:?} (symbol, quantity):",
            balance.portfolio.name
        ),
        Lang::Ko => println!("{:?} 보유 종목과 수량:", balance.portfolio.name),
    }
    if balance.shares.is_empty() {
        println!("{}", t("No held symbols.", "보유 중인 종목이 없습니다."));
    }
    for (symbol, qty) in &balance.shares {
        println!("  {}  {}", symbol.escape_debug(), qty.normalize());
    }
    compare::show_summed(&balance, lang);
    if let Some(cash) = balance.cash {
        let currency = balance
            .portfolio
            .cash_currency()
            .unwrap_or(t("currency unknown", "통화 미확인"));
        println!(
            "{}: {} {currency}",
            t("Cash", "현금"),
            entry::balance_amount(cash, currency)
        );
    } else {
        println!(
            "{}",
            t(
                "Yahoo does not show a cash balance for this portfolio.",
                "야후에 이 포트폴리오의 현금 잔액이 표시되지 않습니다."
            )
        );
    }
    if !balance.portfolio.is_watchlist() {
        println!(
            "{}",
            lang.cash_mode(balance.portfolio.cash_performance.as_deref())
        );
    }
    if (!balance.sold.is_empty() || !balance.listed.is_empty())
        && ask.yes_no(t(
            "Show sold-out and listed-only symbols",
            "전량 매도했거나 목록에만 있는 종목도 볼까요?",
        ))?
    {
        for symbol in &balance.sold {
            println!(
                "  {}  0 ({})",
                symbol.escape_debug(),
                t("sold out", "전량 매도")
            );
        }
        for symbol in &balance.listed {
            println!(
                "  {}  {}",
                symbol.escape_debug(),
                t("listed only", "목록에만 있음")
            );
        }
    }
    Ok(())
}

pub(crate) fn describe(t: &Transaction, currency: &str, unit: &str, lang: Lang) -> String {
    let day = t.date.as_deref().map_or_else(
        || lang.text("no date", "날짜 없음").to_owned(),
        |day| lang.day(day),
    );
    let kind = t
        .kind
        .as_deref()
        .map_or_else(|| lang.text("entry", "내역"), |kind| lang.kind(kind));
    let quantity = t.quantity.map_or_else(|| "?".into(), |n| n.to_string());
    let body = match (t.symbol.as_deref(), t.price, lang) {
        (Some(symbol), Some(price), Lang::En) => {
            format!(
                "{quantity} {} at {}",
                symbol.escape_debug(),
                entry::money(price, unit)
            )
        }
        (Some(symbol), Some(price), Lang::Ko) => format!(
            "{} {quantity}주, 단가 {}",
            symbol.escape_debug(),
            entry::money(price, unit)
        ),
        _ => t.quantity.map_or_else(
            || "?".to_owned(),
            |amount| entry::money(amount, t.currency.as_deref().unwrap_or(currency)),
        ),
    };
    let fee = t.commission.map_or_else(String::new, |value| {
        format!(
            ", {} {}",
            lang.text("fee", "수수료"),
            entry::money(value, currency)
        )
    });
    let note = t
        .note
        .as_deref()
        .and_then(entry::shown_note)
        .map_or_else(String::new, |text| {
            format!(", {} {text:?}", lang.text("note", "메모"))
        });
    format!(
        "{}  {} {body}{fee}{note}",
        day.escape_debug(),
        kind.escape_debug()
    )
}

fn review(session: &mut Session, target: &Portfolio, ask: &mut Terminal<'_>) -> Result<()> {
    let lang = ask.language();
    let t = |en, ko| lang.text(en, ko);
    let portfolio = target.id.as_str();
    let currency = target
        .currency
        .as_deref()
        .unwrap_or(t("currency unknown", "통화 미확인"));
    let mut rows = session.transactions(portfolio)?;
    rows.extend(session.cash_entries(portfolio)?);
    rows.sort_by(|a, b| b.date.cmp(&a.date));
    let visible: Vec<_> = rows.iter().filter(|row| row.id.is_some()).collect();
    if visible.is_empty() {
        println!(
            "{}",
            t(
                "There are no entries to review. Choose Add trades first.",
                "확인할 내역이 없습니다. 먼저 거래를 넣어 주세요."
            )
        );
        return Ok(());
    }
    println!("{}: {:?}", t("Recent entries", "최근 내역"), target.name);
    let mut shown = 0;
    let original = loop {
        let end = (shown + 15).min(visible.len());
        for (i, row) in visible.iter().enumerate().take(end).skip(shown) {
            let unit = row
                .symbol
                .as_deref()
                .and_then(|s| session.cached_quote(s))
                .and_then(|q| q.currency);
            println!(
                "  {}. {}",
                i + 1,
                describe(
                    row,
                    currency,
                    unit.as_deref()
                        .unwrap_or(t("unit unverified", "단위 미확인")),
                    lang
                )
            );
        }
        shown = end;
        let more = shown < visible.len();
        if more {
            println!(
                "{}",
                t(
                    "Type + to see older entries.",
                    "이전 내역을 더 보려면 +를 입력하세요."
                )
            );
        }
        let choice = ask.ask(
            t("Entry number (0 to go back)", "내역 번호 (돌아가려면 0)"),
            Some(("0", "0")),
            |text| {
                if more && matches!(text.to_ascii_lowercase().as_str(), "+" | "more" | "더 보기")
                {
                    return Some(None);
                }
                if matches!(
                    text.to_ascii_lowercase().as_str(),
                    "back" | "go back" | "돌아가기"
                ) {
                    return Some(Some(0));
                }
                text.parse::<usize>().ok().filter(|&n| n <= shown).map(Some)
            },
            t(
                "Choose a number from the list.",
                "목록에 있는 번호를 골라 주세요.",
            ),
        )?;
        match choice {
            None => continue,
            Some(0) => return Ok(()),
            Some(n) => break visible[n - 1],
        }
    };
    let action = ask.ask(
        t(
            "1. Correct   2. Delete   0. Back",
            "1. 수정   2. 삭제   0. 돌아가기",
        ),
        Some(("0", "0")),
        |text| match text.to_ascii_lowercase().as_str() {
            "1" | "correct" | "c" | "edit" | "수정" => Some(1),
            "2" | "delete" | "d" | "삭제" => Some(2),
            "0" | "back" | "b" | "돌아가기" => Some(0),
            _ => None,
        },
        t("Enter 1, 2 or 0.", "1, 2, 0 중 하나를 입력하세요."),
    )?;
    if action == 0 {
        return Ok(());
    }
    // Look up just the selected symbol, not every symbol in a long portfolio.
    let quote = original
        .symbol
        .as_deref()
        .map(|symbol| entry::checked_quote(session, symbol))
        .transpose()?;
    let unit = match &quote {
        Some(entry::Checked::Quoted(q)) => q.currency.as_deref(),
        _ => None,
    };
    if let Some(symbol) = original.symbol.as_deref()
        && let Some(warning) = lang.quote_warning(symbol, unit, currency)
    {
        println!("{warning}");
    }
    let unit = unit.unwrap_or(t("unit unverified", "단위 미확인"));
    if action == 2 {
        let plan = session.plan_delete_entry(portfolio, original, &rows)?;
        println!(
            "{} {}",
            t("Preview: delete", "삭제할 내역:"),
            describe(&plan.entry, currency, unit, lang)
        );
        if ask.yes_no(t(
            "Delete this entry in Yahoo?",
            "야후에서 이 내역을 삭제할까요?",
        ))? {
            lang.saving();
            session.apply_delete(plan)?;
            let next = match original.kind.as_deref() {
                Some("DEPOSIT" | "WITHDRAWAL") => t(
                    "To put it back, choose 6.",
                    "다시 기록하려면 6번을 선택하세요.",
                ),
                Some("FEE" | "INCOME") => t(
                    "To put it back, import a cash row from a file.",
                    "다시 넣으려면 파일에 현금 내역을 적어 불러오세요.",
                ),
                _ => t(
                    "To put it back, use Add trades.",
                    "다시 기록하려면 1번을 선택하세요.",
                ),
            };
            println!(
                "{} {next}",
                t(
                    "Confirmed in Yahoo: entry deleted.",
                    "야후에서 삭제를 확인했습니다."
                )
            );
            lang.cash_after_save(session, portfolio)?;
        } else {
            println!("{}", lang.finished(0));
        }
    }
    if action == 1 {
        let current_date = original.date.as_deref().unwrap_or("");
        let shown = chrono::NaiveDate::parse_from_str(current_date, "%Y%m%d").map_or_else(
            |_| current_date.to_owned(),
            |d| d.format("%Y-%m-%d").to_string(),
        );
        let today = entry::today();
        let date = loop {
            let date = ask.ask(
                if original.symbol.is_some() {
                    t("Trade date (YYYY-MM-DD)", "날짜 (YYYY-MM-DD)")
                } else {
                    t("Date (YYYY-MM-DD)", "날짜 (YYYY-MM-DD)")
                },
                Some((&shown, current_date)),
                csv::date,
                t(
                    "Enter a calendar date such as 2026-12-15.",
                    "연도부터 실제 날짜를 입력해 주세요. 예: 2026-12-15",
                ),
            )?;
            if date <= today {
                break date;
            }
            println!(
                "{}",
                t(
                    "The trade date cannot be after today.",
                    "거래일은 오늘보다 뒤일 수 없습니다."
                )
            );
        };
        let quantity = original.quantity.map(|n| n.to_string()).unwrap_or_default();
        let field = if original.symbol.is_some() {
            t("Quantity", "수량").to_owned()
        } else {
            format!(
                "{} ({})",
                t("Amount", "금액"),
                original.currency.as_deref().unwrap_or(currency)
            )
        };
        let amount = ask.ask(
            &field,
            Some((&quantity, &quantity)),
            |text| entry::hand_number(text, false),
            t(
                "Enter a positive number, e.g. 1,234.56.",
                "0보다 큰 숫자를 입력해 주세요. 예: 1,234.56",
            ),
        )?;
        let price = if original.symbol.is_some() {
            let current = original.price.map(|n| n.to_string()).unwrap_or_default();
            Some(ask.ask(
                &format!("{} ({unit})", t("Unit price", "단가")),
                Some((&current, &current)),
                |text| entry::hand_number(text, false),
                t(
                    "Enter a positive price, e.g. 1,234.56.",
                    "0보다 큰 가격을 입력해 주세요. 예: 1,234.56",
                ),
            )?)
        } else {
            None
        };
        let fields = Fields {
            date: (date != current_date).then_some(date),
            quantity: (Some(amount) != original.quantity).then_some(amount),
            price: price.filter(|n| Some(*n) != original.price),
            ..Fields::default()
        };
        if fields.date.is_none() && fields.quantity.is_none() && fields.price.is_none() {
            println!("{}", t("No fields changed.", "바뀐 내용이 없습니다."));
            return Ok(());
        }
        let plan = session.plan_edit_entry(portfolio, original, &rows, &fields)?;
        println!(
            "{}: {}\n{}: {}",
            t("Before", "수정 전"),
            describe(&plan.before, currency, unit, lang),
            t("After", "수정 후"),
            describe(&plan.after, currency, unit, lang)
        );
        match lang {
            Lang::En => {
                for warning in &plan.warnings {
                    eprintln!("Warning: {warning}");
                }
            }
            Lang::Ko => entry::cash_warnings(&plan.warnings),
        }
        if ask.yes_no(t(
            "Save this correction in Yahoo?",
            "야후에 이 수정 내용을 저장할까요?",
        ))? {
            lang.saving();
            session.apply_edit(plan)?;
            println!(
                "{}",
                t(
                    "Confirmed in Yahoo: correction saved.",
                    "야후에 수정한 내용을 저장했습니다."
                )
            );
            lang.cash_after_save(session, portfolio)?;
        } else {
            println!("{}", lang.finished(0));
        }
    }
    Ok(())
}

pub fn error_ko(error: &Error) -> String {
    let raw = error.to_string();
    let msg = match error {
        Error::Cancelled => "저장하지 않았습니다.",
        Error::Login(LoginFailure::NoBrowser, _) => {
            "로그인 창을 열 브라우저를 찾지 못했습니다. Chrome, Edge, Chromium 중 하나를 설치하거나 설정의 브라우저 경로를 확인한 뒤 다시 실행하세요."
        }
        Error::Login(LoginFailure::WindowClosed | LoginFailure::TimedOut, _) => {
            "로그인 창에서 로그인을 마치지 못했습니다. 다시 실행해 야후 파이낸스가 열릴 때까지 기다려 주세요."
        }
        Error::Login(LoginFailure::NotSignedIn, _) | Error::NoSession(_) | Error::SignedOut(_) => {
            "야후 로그인 상태를 확인하지 못했습니다. yhfolio를 다시 열어 로그인하세요."
        }
        Error::Refused(_) | Error::Resting(_) => {
            let wait = raw
                .split_ascii_whitespace()
                .collect::<Vec<_>>()
                .windows(2)
                .find_map(|w| {
                    (w[1].starts_with("minute") || w[1] == "more")
                        .then(|| w[0].parse::<u64>().ok())
                        .flatten()
                });
            let why = if raw.starts_with("Could not check") {
                "야후가 요청을 거부해 종목을 확인하지 못했습니다."
            } else {
                "야후가 요청을 거부했습니다."
            };
            return wait.map_or_else(
                || format!("{why} 잠시 기다린 뒤 다시 시도하세요."),
                |minutes| format!("{why} {minutes}분 뒤 다시 시도하세요."),
            );
        }
        Error::UnknownResult(_) | Error::NotReadBack { .. } => {
            "변경 결과를 확인하지 못했습니다. 다시 요청하기 전에 야후에서 현재 내역을 먼저 확인하세요."
        }
        Error::SharesDiffer(_) => {
            "야후에서 확인한 수량과 예상 수량이 다릅니다. 증권사 내역과 다시 맞춰 보세요."
        }
        Error::Other(_) if raw.contains("입력이 끝나") => {
            "입력이 끝나 이 작업은 반영하지 않았습니다."
        }
        Error::Other(_) if raw.starts_with("The portfolio changed since") => {
            "확인하는 동안 포트폴리오가 바뀌어 저장하지 않았습니다. 다시 확인해 주세요."
        }
        Error::Other(_)
            if raw.contains("changed since")
                || raw.contains("no such transaction")
                || raw.contains("not unique") =>
        {
            "선택한 내역을 다시 확인해야 합니다. 야후에 반영하지 않았으니 최근 내역 목록을 다시 열어 골라 주세요."
        }
        Error::Other(_) if raw.contains("exists already") => {
            "이미 같은 이름의 포트폴리오가 있습니다. 다른 이름을 사용하세요."
        }
        Error::Other(_) if raw.starts_with("Could not check") => {
            "종목을 확인하지 못했습니다. 인터넷 연결과 야후 파이낸스를 확인한 뒤 다시 시도하세요."
        }
        Error::Other(_)
            if raw.contains("no such symbol")
                || raw.contains("invalid symbol")
                || raw.starts_with("Yahoo did not find") =>
        {
            "종목 코드를 확인하지 못했습니다. 야후 파이낸스에서 거래소 접미사까지 확인한 뒤 다시 미리 보세요."
        }
        Error::Other(_) if raw.starts_with("Yahoo gave no answer") => {
            "야후에서 답을 받지 못했습니다. 인터넷 연결과 야후 파이낸스가 열리는지 확인한 뒤 다시 읽어 보세요."
        }
        Error::Other(_) if raw.contains("HTTP 5") || raw.contains("changed its") => {
            "야후의 응답을 처리하지 못했습니다. 야후 파이낸스에서 현재 내역을 확인하고 나중에 다시 시도하세요."
        }
        Error::Other(_) if raw.contains("no portfolio") || raw.contains("No portfolios") => {
            "포트폴리오를 찾지 못했습니다. yhfolio를 다시 열고 포트폴리오를 고르거나 새로 만드세요."
        }
        Error::Other(_) if raw.contains("config.json") || raw.contains("accounts.json") => {
            "설정 파일을 읽지 못했습니다. 설정 파일이 올바른 JSON인지 확인한 뒤 다시 열어 보세요."
        }
        Error::Other(_) => {
            "작업을 끝내지 못했습니다. 변경을 요청했다면 야후에서 현재 내역을 먼저 확인한 뒤 다시 시도하세요."
        }
    };
    msg.to_owned()
}

pub fn hint(error: &Error) -> Option<&'static str> {
    if matches!(error, Error::Login(LoginFailure::NoBrowser, _)) {
        return Some("Install or open Chrome, Edge or Chromium, then try yhfolio login again.");
    }
    if matches!(error, Error::Refused(_) | Error::Resting(_)) {
        return Some("Wait for the time shown before running another Yahoo command.");
    }
    let message = error.to_string();
    if message.starts_with("Yahoo gave no answer") {
        Some(
            "Check your connection and whether Yahoo Finance opens in a browser. Try the read again later.",
        )
    } else if message.contains("no such symbol") || message.contains("invalid symbol") {
        Some(
            "Look up the ticker on Yahoo Finance, including its exchange suffix, then preview again.",
        )
    } else if message.contains("no portfolio") {
        Some("Run yhfolio to pick a portfolio by number or name.")
    } else if message.contains("no such transaction") {
        Some("Run yhfolio and choose Review for the current list of entries.")
    } else {
        None
    }
}
