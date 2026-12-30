//! Replay the first-use guide with fake inputs and a local endpoint. On Unix, --nocapture
//! also prints the two real PTY transcripts used for the animated demos.
#![forbid(unsafe_code)]
mod support;

use support::{Faults, Home, Stub};

const BIN: &str = env!("CARGO_BIN_EXE_yhfolio");

#[test]
#[ignore = "manual loopback fixture for a fresh README reviewer; Enter stops it"]
fn reviewer_loopback() {
    let stub = Stub::start(Faults {
        empty: true,
        ..Faults::default()
    });
    println!("REVIEW_LOOPBACK {}", stub.url);
    std::io::stdin().read_line(&mut String::new()).unwrap();
}

#[test]
#[ignore = "interactive recording with the sample account; choose Exit to stop"]
fn record_menu() {
    use std::io::IsTerminal;
    assert!(
        std::io::stdin().is_terminal(),
        "Run in a terminal with --nocapture"
    );
    let home = Home::with_sample();
    let stub = Stub::start(Faults::default());
    let status = home
        .command(BIN, &stub.url, &[])
        .env(
            "YHFOLIO_LANG",
            std::env::var("YHFOLIO_LANG").unwrap_or_else(|_| "en".into()),
        )
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn readme_first_use() {
    let home = Home::empty();
    let stub = Stub::start(Faults::default());
    home.put(
        "cookies.txt",
        &format!(
            ".yahoo.com\tTRUE\t/\tTRUE\t0\tT\t{0}\n.yahoo.com\tTRUE\t/\tTRUE\t0\tY\t{0}\n",
            support::SECRET,
        ),
    );
    home.put(
        "trades.csv",
        "date,type,symbol,quantity,price,fee,note\n2026-12-15,BUY,FERN,2,9.25,0.05,Sample fill\n",
    );
    home.put(
        "trades.json",
        r#"{"portfolio":"p_41","trades":[{"type":"BUY","symbol":"FERN","date":"20261215","quantity":2,"price":9.25,"commission":0.05,"note":"Sample fill"}]}"#,
    );
    home.put(
        "broker.json",
        r#"{"cash": 43.90, "shares": {"FERN": 27, "MOSS": 6}}"#,
    );
    home.put(
        ".config/yhfolio/accounts.json",
        r#"{"default": {"p_41": {"buy_rate": "0", "sell_rate": "0", "sell_tax_rate": "0", "dividend_tax_rate": "0.12", "dividend_tax_since": "20261220"}}}"#,
    );
    let run = |args: &[&str]| {
        let out = home.run(BIN, &stub.url, args);
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(out.stderr.is_empty());
        assert!(!text.contains(support::SECRET));
        println!("$ yhfolio {}\n{text}", args.join(" "));
        text
    };
    assert_eq!(
        run(&["--version"]).trim(),
        concat!("yhfolio ", env!("CARGO_PKG_VERSION"))
    );
    assert!(run(&["help", "add"]).contains("--columns"));
    run(&["login", "--with", "file", "--file", "cookies.txt"]);
    assert!(run(&["list"]).contains("p_41  Orchard"));
    let add = ["add", "trades.csv", "--portfolio", "p_41"];
    let preview = run(&add);
    assert!(
        preview.contains("2026-12-15 (Tue)  BUY 2 FERN (Fern Example) at 9.25 USD, fee 0.05 USD")
    );
    assert_eq!(run(&["add", "trades.json"]), preview);
    assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    assert!(
        run(&["add", "trades.csv", "--portfolio", "p_41", "--apply"])
            .contains("Confirmed in Yahoo: 1 entry saved.")
    );
    let check = run(&["check", "p_41", "--broker", "broker.json"]);
    assert!(
        check.contains("share differences: none") && check.contains("remainder 0.00"),
        "{check}"
    );
    let out = run(&["add", "trades.csv", "--portfolio", "p_41", "--json"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["data"]["plan"]["already_there_trades"], 1);
    run(&["help"]);
}

#[cfg(unix)]
mod terminal {
    use super::*;
    use nix::{
        poll::{PollFd, PollFlags, poll},
        pty::openpty,
    };
    use std::{
        fs::File,
        io::{Read, Write},
        os::fd::AsFd,
        process::{Child, Stdio},
    };

    struct Terminal {
        child: Child,
        master: File,
        seen: Vec<u8>,
        cursor: usize,
    }

    impl Drop for Terminal {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    impl Terminal {
        fn open(home: &Home, stub: &Stub, lang: &str, args: &[&str]) -> Self {
            Self::configured(home, stub, args, |command| {
                command.env("YHFOLIO_LANG", lang);
            })
        }

        fn configured(
            home: &Home,
            stub: &Stub,
            args: &[&str],
            setup: impl FnOnce(&mut std::process::Command),
        ) -> Self {
            let tty = openpty(None, None).unwrap();
            let slave = File::from(tty.slave);
            let mut command = home.command(BIN, &stub.url, args);
            setup(&mut command);
            let child = command
                .stdin(Stdio::from(slave.try_clone().unwrap()))
                .stdout(Stdio::from(slave.try_clone().unwrap()))
                .stderr(Stdio::from(slave))
                .spawn()
                .unwrap();
            Self {
                child,
                master: File::from(tty.master),
                seen: vec![],
                cursor: 0,
            }
        }

        fn interrupt(&self) {
            use nix::{
                sys::signal::{Signal, kill},
                unistd::Pid,
            };
            kill(
                Pid::from_raw(i32::try_from(self.child.id()).unwrap()),
                Signal::SIGINT,
            )
            .unwrap();
        }

        fn wait_for(&mut self, text: &str) {
            loop {
                if let Some(i) = self.seen[self.cursor..]
                    .windows(text.len())
                    .position(|bytes| bytes == text.as_bytes())
                {
                    self.cursor += i + text.len();
                    return;
                }
                let mut fd = [PollFd::new(self.master.as_fd(), PollFlags::POLLIN)];
                assert_ne!(
                    poll(&mut fd, 8000_u16).unwrap(),
                    0,
                    "waiting for {text:?}; got {:?}",
                    String::from_utf8_lossy(&self.seen)
                );
                let mut bytes = [0; 512];
                let n = self.master.read(&mut bytes).unwrap();
                assert_ne!(n, 0, "PTY ended before {text:?}");
                self.seen.extend_from_slice(&bytes[..n]);
            }
        }

        fn answer(&mut self, prompt: &str, text: &str) {
            self.wait_for(prompt);
            self.reply(text);
        }

        fn reply(&mut self, text: &str) {
            writeln!(self.master, "{text}").unwrap();
        }
    }

    #[test]
    fn reviewer_eight_steps_replayed_in_both_languages() {
        for lang in ["en", "ko"] {
            let t = |en, ko| if lang == "ko" { ko } else { en };
            let home = Home::empty();
            home.session("default");
            let stub = Stub::start(Faults {
                empty: true,
                ..Faults::default()
            });
            let job = t("Choose a number [0]: ", "메뉴 번호 [0]: ");
            let side = t("Buy or sell [buy]: ", "매수 / 매도 [매수]: ");
            let symbol = t(
                "Yahoo symbol (e.g. AAPL, 005930.KS): ",
                "야후 종목 코드 (예: AAPL, 005930.KS): ",
            );
            let qty = t("Quantity (e.g. 0.5): ", "수량 (예: 0.5): ");
            let price = t("Unit price (USD): ", "단가 (USD): ");
            let date = t(
                "Trade date at the exchange (e.g. 2026-12-15) [",
                "거래일, 거래소 현지 날짜 (예: 2026-12-15) [",
            );
            let another = t(
                "Add another trade? [y/N, Enter = no]: ",
                "거래를 한 건 더 입력할까요? [예/아니요, Enter = 아니요]: ",
            );
            let save = t(
                "Save these in Yahoo? [y/N, Enter = no]: ",
                "야후에 저장할까요? [예/아니요, Enter = 아니요]: ",
            );
            let saved = t(
                "Confirmed in Yahoo: 1 entry saved.",
                "야후에 1건을 저장했습니다.",
            );
            let yes = t("yes", "예");
            let choose_entry = t(
                "Entry number (0 to go back) [0]: ",
                "내역 번호 (돌아가려면 0) [0]: ",
            );
            let which_action = t(
                "1. Correct   2. Delete   0. Back [0]: ",
                "1. 수정   2. 삭제   0. 돌아가기 [0]: ",
            );
            let today = chrono::Local::now()
                .date_naive()
                .format("%Y-%m-%d")
                .to_string();

            // 1–3: first startup, create a portfolio, and save a guided trade.
            let mut blank = Terminal::open(&home, &stub, lang, &[]);
            blank.answer(t("New portfolio name: ", "새 포트폴리오 이름: "), "");
            assert!(blank.child.wait().unwrap().success());
            assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
            let mut run = Terminal::open(&home, &stub, lang, &[]);
            for (p, a) in [
                (
                    t("New portfolio name: ", "새 포트폴리오 이름: "),
                    "Practice",
                ),
                (
                    t(
                        "Currency for totals and cash (e.g. EUR, JPY, USD): ",
                        "평가액과 현금 잔액을 표시할 통화 (원화 KRW, 달러 USD 등): ",
                    ),
                    "USD",
                ),
                (
                    t(
                        "Should trades change the cash balance?",
                        "매매에 따라 현금 잔액도 바뀌게 할까요?",
                    ),
                    yes,
                ),
                (
                    t(
                        "Create it in Yahoo? [y/N, Enter = no]: ",
                        "야후에 만들까요? [예/아니요, Enter = 아니요]: ",
                    ),
                    yes,
                ),
                (job, "1"),
                (side, ""),
                (symbol, "FERN"),
                (qty, "2"),
                (price, "9.52"),
                (date, ""),
                (another, ""),
                (save, yes),
            ] {
                run.answer(p, a);
            }
            run.wait_for(saved);
            run.wait_for(t(
                "To correct this entry, choose 2 in the menu.",
                "방금 저장한 내역을 고치려면 메뉴에서 2번을 고르세요.",
            ));
            run.answer(job, "0");
            assert!(run.child.wait().unwrap().success());
            let transcript = String::from_utf8_lossy(&run.seen).replace('\r', "");
            assert!(transcript.contains(t(
                "This choice affects only the balance shown in Yahoo, not your brokerage account.",
                "야후에 표시되는 잔액만 달라집니다. 증권사 계좌에는 영향이 없습니다.",
            )));
            println!("{transcript}");

            // 4: find the hint in the one-line preview, then save.
            let buy = |apply: bool| {
                let mut args = vec!["buy", "AAPL", "0.5", "225.50"];
                if apply {
                    args.push("--apply");
                }
                let out = home.run(BIN, &stub.url, &args);
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                String::from_utf8(out.stdout).unwrap()
            };
            let preview = buy(false);
            println!("$ yhfolio buy AAPL 0.5 225.50\n{preview}");
            assert!(preview.contains("Apple Inc.") && preview.contains("with --apply"));
            assert!(
                preview.contains("Current Yahoo cash: not shown. Trades change cash.")
                    && !preview.contains("after these entries")
            );
            assert!(!preview.contains("Duplicates skipped"));
            assert!(buy(true).contains("Confirmed in Yahoo: 1 entry saved."));

            // 5: correct one row, delete the other, then re-enter it using the on-screen hint.
            let mut run = Terminal::open(&home, &stub, lang, &[]);
            let date_default = format!(
                "{} [{today}]: ",
                t("Trade date (YYYY-MM-DD)", "날짜 (YYYY-MM-DD)")
            );
            for (p, a) in [
                (job, "2"),
                (choose_entry, "1"),
                (which_action, "1"),
                (&date_default, ""),
                (t("Quantity [2]: ", "수량 [2]: "), ""),
                (
                    t("Unit price (USD) [9.52]: ", "단가 (USD) [9.52]: "),
                    "9.25",
                ),
                (
                    t(
                        "Save this correction in Yahoo? [y/N, Enter = no]: ",
                        "야후에 이 수정 내용을 저장할까요? [예/아니요, Enter = 아니요]: ",
                    ),
                    yes,
                ),
                (job, "2"),
                (choose_entry, "2"),
                (which_action, "2"),
                (
                    t(
                        "Delete this entry in Yahoo? [y/N, Enter = no]: ",
                        "야후에서 이 내역을 삭제할까요? [예/아니요, Enter = 아니요]: ",
                    ),
                    yes,
                ),
            ] {
                run.answer(p, a);
            }
            run.wait_for(t(
                "To put it back, use Add trades.",
                "다시 기록하려면 1번을 선택하세요.",
            ));
            run.answer(job, "0");
            assert!(run.child.wait().unwrap().success());
            println!("{}", String::from_utf8_lossy(&run.seen).replace('\r', ""));
            assert!(buy(true).contains("Confirmed in Yahoo: 1 entry saved."));

            // 6: Yahoo only tracks cash after the first cash row.
            let mut run = Terminal::open(&home, &stub, lang, &[]);
            for (p, a) in [
                (job, t("Record a deposit or withdrawal", "입출금 기록하기")),
                (
                    t("1. Deposit   2. Withdrawal: ", "1. 입금   2. 출금: "),
                    t("deposit", "입금"),
                ),
                (t("Amount (USD): ", "금액 (USD): "), "200"),
                (
                    t("Date (e.g. 2026-12-15) [", "입출금일 (예: 2026-12-15) ["),
                    "",
                ),
                (save, yes),
            ] {
                run.answer(p, a);
            }
            run.wait_for(t(
                "Yahoo cash after saving: 68.75 USD",
                "저장 후 야후 현금 잔액: 68.75 USD",
            ));
            for (p, a) in [
                (job, "3"),
                (
                    t("Broker quantity for AAPL: ", "증권사의 AAPL 보유 수량: "),
                    "1.5",
                ),
                (
                    t("Broker quantity for FERN: ", "증권사의 FERN 보유 수량: "),
                    "2",
                ),
                (
                    t(
                        "Broker cash balance (USD, not buying power): ",
                        "증권사 현금 잔액 (USD, 주문 가능 금액 아님): ",
                    ),
                    "68.25",
                ),
            ] {
                run.answer(p, a);
            }
            run.wait_for(t("Matching symbols: 1 of 2.", "수량 일치: 1/2종목."));
            run.wait_for(t("Yahoo has 1 fewer share.", "야후가 1주 적습니다."));
            run.wait_for(t("Yahoo has 0.50 USD more.", "야후가 0.50 USD 많습니다."));
            run.wait_for(t(
                "Correct the share counts first, then compare again.",
                "보유 수량부터 맞춘 뒤 다시 대조하세요.",
            ));
            run.answer(job, "4");
            run.wait_for(t("Cash: 68.75 USD", "현금: 68.75 USD"));

            // 7: bad ticker, quantity, future and ambiguous date never reach preview; then Ctrl-C.
            run.answer(job, "1");
            run.answer(side, "");
            run.answer(symbol, "");
            run.answer(symbol, "ZZZNOTREAL");
            run.wait_for(t(
                "Yahoo did not find ZZZNOTREAL.",
                "야후에서 ZZZNOTREAL을 찾지 못했습니다.",
            ));
            run.answer(symbol, "FERN");
            run.answer(qty, "abc");
            run.wait_for(t(
                "Enter a number greater than zero.",
                "0보다 큰 숫자를 입력해 주세요.",
            ));
            run.answer(qty, "1");
            run.answer(price, "1.00");
            let tomorrow = (chrono::Local::now().date_naive() + chrono::Days::new(1))
                .format("%Y-%m-%d")
                .to_string();
            run.answer(date, &tomorrow);
            run.wait_for(t(
                "The date cannot be after today.",
                "오늘 이후 날짜는 입력할 수 없습니다.",
            ));
            run.answer(date, "03/04/2026");
            run.wait_for(t(
                "Use a real year-first date:",
                "날짜는 연도부터 입력해 주세요.",
            ));
            run.answer(date, "/cancel");
            run.wait_for(t("Nothing was saved.", "저장하지 않았습니다."));
            // A full preview declined with Enter must not send any of the batch.
            let before = stub.log().len();
            for (ticker, warning) in [
                (
                    "ZZZNOTREAL",
                    t(
                        "Keeping it as a delisted holding",
                        "상장폐지 종목으로 기록합니다",
                    ),
                ),
                (
                    "QUOTEFAIL",
                    t(
                        "Could not check QUOTEFAIL",
                        "QUOTEFAIL을 확인하지 못했습니다",
                    ),
                ),
            ] {
                run.answer(job, "1");
                run.answer(side, "");
                run.answer(symbol, ticker);
                if ticker == "ZZZNOTREAL" {
                    run.answer(symbol, "/keep");
                }
                run.answer(qty, "1");
                run.answer(
                    t("Unit price (unit unverified): ", "단가 (단위 미확인): "),
                    "1",
                );
                run.answer(date, "");
                run.answer(another, "");
                run.wait_for(warning);
                run.answer(save, "");
            }
            for (p, a) in [
                (job, "1"),
                (side, ""),
                (symbol, "FERN"),
                (qty, "1"),
                (price, "1"),
                (date, ""),
                (another, ""),
                (save, ""),
            ] {
                run.answer(p, a);
            }
            run.wait_for(t("No changes made.", "저장하지 않았습니다."));
            assert!(
                stub.log()[before..]
                    .iter()
                    .all(|line| line.starts_with("GET "))
            );
            for (p, a) in [
                (job, "1"),
                (side, ""),
                (symbol, "FERN"),
                (qty, "1"),
                (price, "1.00"),
                (date, ""),
                (another, yes),
                (side, ""),
                (symbol, "AAPL"),
            ] {
                run.answer(p, a);
            }
            run.wait_for(qty);
            run.interrupt();
            run.wait_for(t("Nothing was saved.", "저장하지 않았습니다."));
            assert_eq!(run.child.wait().unwrap().code(), Some(130));
            println!("{}", String::from_utf8_lossy(&run.seen).replace('\r', ""));

            // 8: no YHFOLIO_LANG; an explicit LC_ALL wins over the other locale settings.
            let mut run = Terminal::configured(&home, &stub, &[], |cmd| {
                cmd.env_remove("YHFOLIO_LANG")
                    .env("LC_ALL", t("en_US.UTF-8", "ko_KR.UTF-8"))
                    .env("LC_MESSAGES", t("ko_KR.UTF-8", "en_US.UTF-8"))
                    .env("LANG", t("ko_KR.UTF-8", "en_US.UTF-8"));
            });
            for (p, a) in [
                (job, "1"),
                (side, ""),
                (symbol, "AAPL"),
                (qty, "0.25"),
                (price, "224.25"),
                (date, ""),
                (another, ""),
                (save, yes),
            ] {
                run.answer(p, a);
            }
            run.wait_for(saved);
            run.answer(job, "0");
            assert!(run.child.wait().unwrap().success());
            println!("{}", String::from_utf8_lossy(&run.seen).replace('\r', ""));
            let tx = home.run(BIN, &stub.url, &["tx", "1", "--json"]);
            let tx: serde_json::Value = serde_json::from_slice(&tx.stdout).unwrap();
            assert_eq!(tx["data"]["total"], 3);
            assert!(
                tx["data"]["entries"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["symbol"] == "FERN" && e["quantity"] == 2.0 && e["price"] == 9.25)
            );
        }
    }

    #[test]
    fn menu_repeats_only_the_approved_matches_and_uses_the_session_date() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults::default());
        let mut run = Terminal::open(&home, &stub, "ko", &[]);
        let menu = "메뉴 번호 [0]: ";
        let target = "포트폴리오 번호 또는 이름: ";
        let duplicate =
            "같은 내역이 이미 있습니다. 하나 더 기록할까요? [예/아니요, Enter = 아니요]: ";
        let save = "야후에 저장할까요?";
        let trade = |run: &mut Terminal,
                     symbol: &str,
                     qty: &str,
                     price: &str,
                     date: &str,
                     another: &str| {
            run.answer("매수 / 매도", "");
            run.answer("야후 종목 코드", symbol);
            run.answer("수량 (예: 0.5)", qty);
            run.answer("단가 (USD)", price);
            run.answer("거래일, 거래소 현지 날짜 (예: 2026-12-15) [", date);
            run.answer("거래를 한 건 더 입력할까요?", another);
        };
        run.answer(menu, "1");
        run.answer(target, "1");
        trade(&mut run, "TQQQ", "1", "20", "", "");
        run.wait_for("2026-12-18 (금)  TQQQ");
        run.answer(save, "");
        run.answer(menu, "1");
        run.answer(target, "1");
        trade(&mut run, "FERN", "18", "8.50", "20260102", "예");
        trade(&mut run, "MOSS", "6", "12.50", "20260105", "");
        run.wait_for("야후에 있는 내역: 2026-01-02 (금)  매수 FERN 18주");
        run.answer(duplicate, "예");
        run.wait_for("야후에 있는 내역: 2026-01-05 (월)  매수 MOSS 6주");
        run.answer(duplicate, "");
        run.wait_for("미리보기:");
        run.wait_for("FERN (Fern Example) 18주");
        run.wait_for(save);
        assert!(stub.log().iter().all(|l| l.starts_with("GET ")));
        run.reply("예");
        run.wait_for("야후에 1건을 저장했습니다.");
        run.answer(menu, "6");
        run.answer(target, "1");
        run.answer("1. 입금", "1");
        run.answer("금액 (USD)", "297.05");
        run.answer("입출금일", "20250101");
        run.wait_for("야후에 있는 내역: 2025-01-01 (수)  입금 297.05 USD");
        run.answer(duplicate, "예");
        run.answer(save, "예");
        run.wait_for("야후에 1건을 저장했습니다.");
        run.answer(menu, "4");
        run.answer(target, "1");
        run.wait_for("FERN  43");
        run.wait_for("MOSS  6");
        run.answer("전량 매도했거나", "");
        run.answer(menu, "0");
        assert!(run.child.wait().unwrap().success());
        assert_eq!(
            stub.log().iter().filter(|l| l.starts_with("POST ")).count(),
            2
        );
        let transcript = String::from_utf8_lossy(&run.seen);
        let hint = "방금 저장한 내역을 고치려면 메뉴에서 2번을 고르세요.";
        assert_eq!(transcript.matches(hint).count(), 1);
        let before = transcript.split_once(hint).unwrap().0;
        assert!(before.contains("야후에 1건을 저장했습니다."));
        println!("REPEAT-MENU\n{transcript}");
    }

    #[test]
    fn cash_only_difference_offers_one_verified_adjustment_or_none() {
        for lang in ["en", "ko"] {
            let t = |en, ko| if lang == "ko" { ko } else { en };
            let home = Home::empty();
            home.session("default");
            let stub = Stub::start(Faults::default());
            let mut run = Terminal::open(&home, &stub, lang, &[]);
            let menu = t("Choose a number [0]: ", "메뉴 번호 [0]: ");
            let compare = |run: &mut Terminal, shares: &str, cash: &str| {
                run.answer(menu, "3");
                run.answer(
                    t("Portfolio number or name", "포트폴리오 번호 또는 이름"),
                    "1",
                );
                run.answer(
                    t("Broker quantity for FERN", "증권사의 FERN 보유 수량"),
                    shares,
                );
                run.answer(
                    t("Broker quantity for MOSS", "증권사의 MOSS 보유 수량"),
                    "6",
                );
                run.answer(t("Broker cash balance", "증권사 현금 잔액"), cash);
            };
            let consent = t(
                "Save this cash adjustment in Yahoo?",
                "야후에 이 잔액 조정을 기록할까요?",
            );
            compare(&mut run, "23.5", "63.25");
            run.wait_for(t("Yahoo has 1.5 more shares.", "야후가 1.5주 많습니다."));
            run.wait_for(t("Correct the share counts first", "보유 수량부터 맞춘 뒤"));
            compare(&mut run, "25", "63.25");
            run.wait_for(t("Yahoo has 0.50 USD less.", "야후가 0.50 USD 적습니다."));
            run.wait_for(t(
                "INCOME 0.50 USD · Note: \"Cash adjustment\"",
                "수입 0.50 USD · 메모: \"잔액 조정\"",
            ));
            run.answer(consent, "");
            run.wait_for(t("No changes made.", "저장하지 않았습니다."));
            assert!(stub.log().iter().all(|l| l.starts_with("GET ")));
            compare(&mut run, "25", "63.25");
            run.answer(consent, "yes");
            run.wait_for(t(
                "Yahoo cash after saving: 63.25 USD",
                "저장 후 야후 현금 잔액: 63.25 USD",
            ));
            compare(&mut run, "25", "61.75");
            run.wait_for(t("WITHDRAWAL 1.50 USD", "출금 1.50 USD"));
            run.answer(consent, "yes");
            run.wait_for(t(
                "Yahoo cash after saving: 61.75 USD",
                "저장 후 야후 현금 잔액: 61.75 USD",
            ));
            compare(&mut run, "25", "61.75");
            run.wait_for(t("Cash matches: 61.75 USD", "현금 일치: 61.75 USD"));
            run.answer(menu, "0");
            assert!(run.child.wait().unwrap().success());
            assert_eq!(
                stub.log().iter().filter(|l| l.starts_with("POST ")).count(),
                2
            );
            println!("ADJUST-MENU-{lang}\n{}", String::from_utf8_lossy(&run.seen));
        }
    }

    #[test]
    fn explicit_language_then_lc_all_lc_messages_and_lang() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults::default());
        for (explicit, all, messages, lang, ko) in [
            (
                None,
                Some("en_US.UTF-8"),
                Some("ko_KR.UTF-8"),
                "ko_KR.UTF-8",
                false,
            ),
            (None, None, Some("ko_KR.UTF-8"), "en_US.UTF-8", true),
            (None, None, None, "ko_KR.UTF-8", true),
            (Some("ko"), Some("en_US.UTF-8"), None, "en_US.UTF-8", true),
        ] {
            let mut run = Terminal::configured(&home, &stub, &[], |cmd| {
                cmd.env("LANG", lang);
                for (key, value) in [
                    ("YHFOLIO_LANG", explicit),
                    ("LC_ALL", all),
                    ("LC_MESSAGES", messages),
                ] {
                    if let Some(value) = value {
                        cmd.env(key, value);
                    } else {
                        cmd.env_remove(key);
                    }
                }
            });
            run.answer(
                if ko {
                    "메뉴 번호 [0]: "
                } else {
                    "Choose a number [0]: "
                },
                "0",
            );
            assert!(run.child.wait().unwrap().success());
        }
    }

    #[test]
    fn interrupt_after_sending_tells_the_person_to_check() {
        for json in [false, true] {
            let home = Home::empty();
            home.session("default");
            let stub = Stub::start(Faults {
                delay_write_reply: true,
                ..Faults::default()
            });
            let mut args = vec!["buy", "FERN", "2", "7.25", "--portfolio", "p_41", "--apply"];
            if json {
                args.push("--json");
            }
            let mut run = Terminal::open(&home, &stub, "en", &args);
            for _ in 0..150 {
                if stub.log().iter().any(|s| s.starts_with("POST ")) {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(stub.log().iter().any(|s| s.starts_with("POST ")));
            run.interrupt();
            if json {
                run.wait_for("\n");
                let result: serde_json::Value = serde_json::from_slice(&run.seen).unwrap();
                assert_eq!(result["yahoo_changed"], "unknown");
                assert_eq!(result["data"]["progress"]["attempted"], 1);
                assert_eq!(result["data"]["progress"]["confirmed"], 0);
                assert!(
                    result["warnings"][0]
                        .as_str()
                        .unwrap()
                        .contains("skips existing entries")
                );
            } else {
                run.wait_for(
                    "A change may have been sent. Check the portfolio before trying again.",
                );
                run.wait_for("Entries sent: 1. Confirmed in Yahoo: 0.");
            }
            assert_eq!(run.child.wait().unwrap().code(), Some(130));
        }
    }

    #[test]
    fn guided_preview_and_consent_use_a_real_terminal_in_both_languages() {
        for lang in ["en", "ko"] {
            let ko = lang == "ko";
            let pick = |en, korean| if ko { korean } else { en };
            let home = Home::empty();
            home.session("default");
            let stub = Stub::start(Faults::default());
            let mut run = Terminal::open(&home, &stub, lang, &["add"]);
            run.answer(
                pick("Portfolio number or name: ", "포트폴리오 번호 또는 이름: "),
                "1",
            );
            run.answer(pick("Buy or sell [buy]: ", "매수 / 매도 [매수]: "), "");
            run.answer(
                pick(
                    "Yahoo symbol (e.g. AAPL, 005930.KS): ",
                    "야후 종목 코드 (예: AAPL, 005930.KS): ",
                ),
                "FERN",
            );
            run.answer(pick("Quantity (e.g. 0.5): ", "수량 (예: 0.5): "), "2");
            run.answer(pick("Unit price (USD): ", "단가 (USD): "), "9.25");
            run.answer(
                pick(
                    "Trade date at the exchange (e.g. 2026-12-15) [",
                    "거래일, 거래소 현지 날짜 (예: 2026-12-15) [",
                ),
                "2026-12-15",
            );
            run.answer(
                pick(
                    "Add another trade? [y/N, Enter = no]: ",
                    "거래를 한 건 더 입력할까요? [예/아니요, Enter = 아니요]: ",
                ),
                "",
            );
            let confirm = pick(
                "Save these in Yahoo? [y/N, Enter = no]: ",
                "야후에 저장할까요? [예/아니요, Enter = 아니요]: ",
            );
            run.wait_for(confirm);
            assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
            run.reply(pick("yes", "예"));
            run.wait_for(pick(
                "Saving in Yahoo. Keep this window open.",
                "야후에 저장하는 중입니다. 창을 닫지 마세요.",
            ));
            run.wait_for(pick(
                "Confirmed in Yahoo: 1 entry saved.",
                "야후에 1건을 저장했습니다.",
            ));
            run.wait_for(pick(
                "Yahoo cash after saving: 44.73 USD",
                "저장 후 야후 현금 잔액: 44.73 USD",
            ));
            run.wait_for(pick(
                "Yahoo may recalculate past dividends; use your broker's cash balance.",
                "야후가 과거 배당을 다시 계산할 수 있으니 현금 잔액은 증권사를 기준으로 보세요.",
            ));
            assert!(run.child.wait().unwrap().success());
            assert!(stub.log().iter().any(|line| line.starts_with("POST ")));
            let text = String::from_utf8(run.seen.clone())
                .unwrap()
                .replace('\r', "");
            assert!(text.contains(pick(
                "2026-12-15 (Tue)  BUY 2 FERN (Fern Example) at 9.25",
                "2026-12-15 (화)  FERN (Fern Example) 2주를 9.25 USD에 매수"
            )));
            println!("GUIDED-{lang}-BEGIN\n$ yhfolio add\n{text}\nGUIDED-{lang}-END");
        }
    }

    #[test]
    fn one_line_asks_only_for_a_portfolio_and_does_not_write_by_default() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults::default());
        let mut run = Terminal::open(&home, &stub, "en", &["buy", "FERN", "2", "9.25"]);
        run.answer("Portfolio number or name: ", "1");
        run.wait_for("BUY 2 FERN (Fern Example) at 9.25");
        assert!(run.child.wait().unwrap().success());
        assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
        let text = String::from_utf8(run.seen.clone())
            .unwrap()
            .replace('\r', "");
        println!("DIRECT-EN-BEGIN\n$ yhfolio buy FERN 2 9.25\n{text}\nDIRECT-EN-END");
    }

    #[test]
    fn guided_enter_defaults_to_no_even_after_a_valid_plan() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults::default());
        let mut run = Terminal::open(&home, &stub, "en", &["add", "--portfolio", "p_41"]);
        for (prompt, answer) in [
            ("Buy or sell [buy]: ", "sell"),
            ("Yahoo symbol (e.g. AAPL, 005930.KS): ", "MOSS"),
            ("Quantity (e.g. 0.5): ", "1"),
            ("Unit price (USD): ", "10"),
            (
                "Trade date at the exchange (e.g. 2026-12-15) [",
                "2026-12-15",
            ),
            ("Add another trade? [y/N, Enter = no]: ", ""),
            ("Save these in Yahoo? [y/N, Enter = no]: ", ""),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("No changes made.");
        assert!(run.child.wait().unwrap().success());
        assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    }

    #[test]
    fn choose_a_korean_listing_by_number_before_the_price_prompt() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults::default());
        let mut run = Terminal::open(&home, &stub, "ko", &["add", "--portfolio", "p_41"]);
        let prompt = "야후 종목 코드 (예: AAPL, 005930.KS): ";
        run.answer("매수 / 매도 [매수]: ", "");
        run.answer(prompt, "삼성전자");
        run.wait_for("야후는 한글 이름으로 찾지 못합니다.");
        run.answer(prompt, "005930");
        run.wait_for("005930에 맞는 종목을 고르세요.");
        run.wait_for("1. 005930.KS  Samsung Electronics");
        run.wait_for("번호나 다른 종목 코드를 입력하세요.");
        let shown = String::from_utf8_lossy(&run.seen);
        assert!(!shown.contains("찾지 못했습니다") && !shown.contains("/keep"));
        run.wait_for(prompt);
        assert!(!stub.log().iter().any(|s| s.contains("/chart/005930.KS")));
        run.reply("1");
        run.answer("수량 (예: 0.5): ", "1");
        run.answer("단가 (KRW): ", "60,5");
        run.wait_for("1,234.56");
        run.answer("단가 (KRW): ", "32,000");
        run.answer("거래일, 거래소 현지 날짜 (예: 2026-12-15) [", "");
        run.answer("거래를 한 건 더 입력할까요?", "");
        run.wait_for("현금 잔액은 야후가 USD 단위로 환산합니다.");
        run.wait_for("32,000 KRW에 매수");
        run.answer("야후에 저장할까요?", "아니요");
        assert!(run.child.wait().unwrap().success());
        assert!(stub.log().iter().all(|s| s.starts_with("GET ")));
        assert_eq!(
            stub.log()
                .iter()
                .filter(|s| s.contains("/finance/search?"))
                .count(),
            1
        );
    }

    #[test]
    fn multi_entry_progress_precedes_confirmation() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults::default());
        home.put(
            "two.csv",
            "date,type,symbol,quantity,price\n20261215,SELL,FERN,2,11\n20261215,BUY,FERN,1,10\n",
        );
        let mut run = Terminal::open(
            &home,
            &stub,
            "en",
            &["add", "two.csv", "--portfolio", "1", "--apply"],
        );
        for line in [
            "SELL 2 FERN",
            "BUY 1 FERN",
            "Saving in Yahoo. Keep this window open.",
            "Saving entry 1 of 2",
            "Saving entry 2 of 2",
            "Confirmed in Yahoo: 2 entries saved.",
            "past dividends after a sale",
        ] {
            run.wait_for(line);
        }
        assert!(run.child.wait().unwrap().success());
    }

    #[test]
    fn menu_recovers_from_a_failed_write_and_lists_cash_for_correction() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults {
            ignore_changes: true,
            ..Faults::default()
        });
        let mut run = Terminal::open(&home, &stub, "en", &[]);
        let menu = "Choose a number [0]: ";
        let portfolio = "Portfolio number or name: ";
        run.answer(menu, "withdraw");
        run.answer(portfolio, "1");
        run.answer("1. Deposit   2. Withdrawal: ", "withdraw");
        run.answer("Amount (USD): ", "1");
        run.answer("Date (e.g. 2026-12-15) [", "20261215");
        run.answer("Save these in Yahoo? [y/N, Enter = no]: ", "yes");
        run.wait_for("Saving in Yahoo.");
        run.wait_for("Confirmed in Yahoo: 0.");
        run.wait_for("yhfolio: ");
        run.answer(menu, "review");
        run.answer(portfolio, "1");
        run.wait_for("FEE 1.08 USD");
        run.wait_for("DEPOSIT 297.05 USD");
        run.answer("Entry number (0 to go back) [0]: ", "back");
        run.answer(menu, "exit");
        assert!(run.child.wait().unwrap().success());
        assert_eq!(
            stub.log().iter().filter(|s| s.starts_with("POST ")).count(),
            1
        );
    }

    #[test]
    fn mixed_menu_shows_current_holdings_and_skips_untracked_cash() {
        let home = Home::empty();
        home.session("default");
        let stub = Stub::start(Faults {
            mixed: true,
            ..Faults::default()
        });
        let mut run = Terminal::open(&home, &stub, "en", &[]);
        run.answer("Choose a number [0]: ", "4");
        run.wait_for("Portfolio number or name: ");
        let list = String::from_utf8_lossy(&run.seen);
        assert!(list.contains("1. \"Orchard\"") && list.contains("7. \"Market notes\""));
        assert!(list.find("Orchard").unwrap() < list.find("Market notes").unwrap());
        assert!(list.contains("Market notes\" (USD) · watch list"));
        run.reply("Large example");
        run.wait_for("SAMPLE50  0.47");
        assert!(!String::from_utf8_lossy(&run.seen).contains("SAMPLE1  0"));
        run.answer(
            "Show sold-out and listed-only symbols [y/N, Enter = no]: ",
            "y",
        );
        run.wait_for("SAMPLE1  0 (sold out)");
        run.answer("Choose a number [0]: ", "3");
        run.answer("Portfolio number or name: ", "No cash example");
        run.answer("Broker quantity for USD=X: ", "0.47");
        run.wait_for("Yahoo does not show a cash balance");
        assert!(!String::from_utf8_lossy(&run.seen).contains("Broker cash balance ("));
        run.answer("Choose a number [0]: ", "0");
        assert!(run.child.wait().unwrap().success());
        assert!(
            stub.log()
                .iter()
                .all(|line| line.starts_with("GET /v7/finance/desktop/portfolio"))
        );
        let mut older = Terminal::open(&home, &stub, "en", &[]);
        older.answer("Choose a number [0]: ", "2");
        older.answer("Portfolio number or name: ", "Large example");
        older.wait_for("Type + to see older entries.");
        older.answer("Entry number (0 to go back) [0]: ", "+");
        older.wait_for("  16. ");
        older.answer("Entry number (0 to go back) [0]: ", "16");
        older.answer("1. Correct   2. Delete   0. Back [0]: ", "0");
        older.answer("Choose a number [0]: ", "0");
        assert!(older.child.wait().unwrap().success());

        let mut watch = Terminal::open(
            &home,
            &stub,
            "en",
            &[
                "buy",
                "LTC-USD",
                "0.02",
                "35.00",
                "--portfolio",
                "Market notes",
                "--apply",
            ],
        );
        watch.wait_for("This is a watch list, not a trade portfolio.");
        watch.answer("Save these in Yahoo? [y/N, Enter = no]: ", "no");
        watch.wait_for("No changes made.");
        assert!(watch.child.wait().unwrap().success());
        assert!(stub.log().iter().all(|line| line.starts_with("GET ")));
    }

    #[test]
    fn korean_menu_localizes_sign_in_create_review_compare_and_errors() {
        let home = Home::empty();
        let stub = Stub::start(Faults::default());
        let mut start = Terminal::open(&home, &stub, "ko", &[]);
        start.answer("지금 로그인할까요? [예/아니요, Enter = 아니요]: ", "아니요");
        assert!(start.child.wait().unwrap().success());
        assert!(stub.log().is_empty());
        home.session("default");
        let mut run = Terminal::open(&home, &stub, "ko", &[]);
        for (prompt, answer) in [
            ("메뉴 번호 [0]: ", "5"),
            ("새 포트폴리오 이름: ", "주말 연습"),
            (
                "평가액과 현금 잔액을 표시할 통화 (원화 KRW, 달러 USD 등): ",
                "JPY",
            ),
            ("매매에 따라 현금 잔액도 바뀌게 할까요?", ""),
            ("야후에 만들까요? [예/아니요, Enter = 아니요]: ", "예"),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("포트폴리오를 만들었습니다.");
        for (prompt, answer) in [
            ("메뉴 번호 [0]: ", "1"),
            ("포트폴리오 번호 또는 이름: ", "Orchard"),
            ("매수 / 매도 [매수]: ", "매도"),
            ("야후 종목 코드 (예: AAPL, 005930.KS): ", "FERN"),
            ("수량 (예: 0.5): ", "26"),
            ("단가 (USD): ", "9.75"),
            ("거래일, 거래소 현지 날짜 (예: 2026-12-15) [", "2026-12-07"),
            ("거래를 한 건 더 입력할까요?", ""),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("공매도나 누락된 거래가 있는지 확인하세요.");
        run.answer("야후에 저장할까요? [예/아니요, Enter = 아니요]: ", "");
        run.wait_for("저장하지 않았습니다.");
        assert!(!String::from_utf8_lossy(&run.seen).contains("short sale"));
        for (prompt, answer) in [
            ("메뉴 번호 [0]: ", "2"),
            ("포트폴리오 번호 또는 이름: ", "Orchard"),
            ("내역 번호 (돌아가려면 0) [0]: ", "1"),
            ("1. 수정   2. 삭제   0. 돌아가기 [0]: ", "수정"),
            ("날짜 (YYYY-MM-DD) [2026-12-01]: ", ""),
            ("수량 [7]: ", "8"),
            ("단가 (USD) [9.75]: ", ""),
            (
                "야후에 이 수정 내용을 저장할까요? [예/아니요, Enter = 아니요]: ",
                "예",
            ),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("야후에 수정한 내용을 저장했습니다.");
        for (prompt, answer) in [
            ("메뉴 번호 [0]: ", "2"),
            ("포트폴리오 번호 또는 이름: ", "Orchard"),
            ("내역 번호 (돌아가려면 0) [0]: ", "1"),
            ("1. 수정   2. 삭제   0. 돌아가기 [0]: ", "삭제"),
            (
                "야후에서 이 내역을 삭제할까요? [예/아니요, Enter = 아니요]: ",
                "예",
            ),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("야후에서 삭제를 확인했습니다.");
        for (prompt, answer) in [
            ("메뉴 번호 [0]: ", "3"),
            ("포트폴리오 번호 또는 이름: ", "Orchard"),
            ("증권사의 FERN 보유 수량: ", "18"),
            ("증권사의 MOSS 보유 수량: ", "6"),
            ("증권사 현금 잔액 (USD, 주문 가능 금액 아님): ", "131"),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("수량 일치: 2/2종목.");
        run.answer("야후에 이 잔액 조정을 기록할까요?", "");
        run.wait_for("저장하지 않았습니다.");
        run.answer("메뉴 번호 [0]: ", "0");
        assert!(run.child.wait().unwrap().success());

        let refused = Stub::start(Faults {
            status: Some(429),
            ..Faults::default()
        });
        let mut run = Terminal::open(&home, &refused, "ko", &[]);
        run.wait_for("야후가 요청을 거부했습니다. 2분 뒤 다시 시도하세요.");
        assert_eq!(run.child.wait().unwrap().code(), Some(1));
    }

    #[test]
    fn new_account_menu_walkthrough() {
        let home = Home::empty();
        let stub = Stub::start(Faults {
            empty: true,
            ..Faults::default()
        });
        let mut signed_out = Terminal::open(&home, &stub, "en", &[]);
        signed_out.answer("Sign in now [y/N, Enter = no]: ", "no");
        assert!(signed_out.child.wait().unwrap().success());
        assert!(stub.log().is_empty());
        home.session("default");
        let mut run = Terminal::open(&home, &stub, "en", &[]);
        for (prompt, answer) in [
            ("New portfolio name: ", "Weekend"),
            ("JPY, USD): ", "eur"),
            ("Should trades change the cash balance?", ""),
            ("Create it in Yahoo? [y/N, Enter = no]: ", "y"),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("Confirmed in Yahoo: \"Weekend\" created.");
        for (symbol, quantity, unit, price, date) in [
            ("VOD.L", "2.5", "Unit price (GBp): ", "94.50", "2026-12-14"),
            (
                "BTC-USD",
                "0.00000002",
                "Unit price (USD): ",
                "2500",
                "2026-12-15",
            ),
        ] {
            for (prompt, answer) in [
                ("Choose a number [0]: ", "1"),
                ("Buy or sell [buy]: ", ""),
                ("Yahoo symbol (e.g. AAPL, 005930.KS): ", symbol),
                ("Quantity (e.g. 0.5): ", quantity),
                (unit, price),
                ("Trade date at the exchange (e.g. 2026-12-15) [", date),
                ("Add another trade? [y/N, Enter = no]: ", ""),
                ("Save these in Yahoo? [y/N, Enter = no]: ", "y"),
            ] {
                run.answer(prompt, answer);
            }
            run.wait_for("Confirmed in Yahoo: 1 entry saved.");
        }
        for (prompt, answer) in [
            ("Choose a number [0]: ", "2"),
            ("Entry number (0 to go back) [0]: ", "1"),
            ("1. Correct   2. Delete   0. Back [0]: ", "correct"),
            ("Trade date (YYYY-MM-DD) [2026-12-15]: ", ""),
            ("Quantity [0.00000002]: ", "0.00000003"),
            ("Unit price (USD) [2500]: ", ""),
            ("Save this correction in Yahoo? [y/N, Enter = no]: ", "yes"),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("Confirmed in Yahoo: correction saved.");
        let before_check = stub.log().len();
        for (prompt, answer) in [
            ("Choose a number [0]: ", "3"),
            ("Broker quantity for BTC-USD: ", "0.00000003"),
            ("Broker quantity for VOD.L: ", "2.5"),
        ] {
            run.answer(prompt, answer);
        }
        run.wait_for("Matching symbols: 2 of 2.");
        run.wait_for("Trades do not change cash.");
        run.wait_for("Comparison only. Nothing was changed.");
        run.answer("Choose a number [0]: ", "0");
        assert!(run.child.wait().unwrap().success());
        assert!(
            !stub.log()[before_check..]
                .iter()
                .any(|line| line.contains("/chart/"))
        );
        println!(
            "MENU-LIFE-BEGIN\n{}\nMENU-LIFE-END",
            String::from_utf8_lossy(&run.seen).replace('\r', "")
        );
    }
}
