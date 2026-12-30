//! Text for people, or with --json one document on stdout that holds everything.
use crate::entry::Lang;
use serde::Serialize;
use serde_json::{Map, Value, json};
use yhfolio::Error;

pub struct Out {
    pub json: bool,
    warnings: Vec<String>,
    data: Map<String, Value>,
}

/// What the envelope says about one finished command.
pub struct Ran<'a> {
    pub command: &'a str,
    pub profile: Option<&'a str>,
    /// For commands that change Yahoo: whether --apply was given.
    pub apply: Option<bool>,
    pub changes_sent: u32,
}

/// A line of text output; nothing with --json.
macro_rules! say {
    ($out:expr, $($text:tt)*) => {
        if !$out.json {
            println!($($text)*);
        }
    };
}
pub(crate) use say;

fn won(amount: i64) -> String {
    let text = amount.unsigned_abs().to_string();
    let sign = if amount < 0 { "-" } else { "" };
    let mut grouped = sign.to_owned();
    for (i, digit) in text.bytes().enumerate() {
        if i > 0 && (text.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(char::from(digit));
    }
    grouped
}

fn returns_ko(report: &yhfolio::returns::Report) {
    use yhfolio::returns::{KOREA_INDEX, US_INDEX, Why, money, rate_symbol};
    let currency = &report.currency;
    let m = |value| money(value, currency);
    let index = match report.index_symbol.as_str() {
        KOREA_INDEX => "KODEX 200 (069500.KS, 수정종가)".to_owned(),
        US_INDEX => "S&P 500 (SPY, 배당 포함)".to_owned(),
        index if index.starts_with('^') => format!("{index} (가격지수, 배당 제외)"),
        other => format!("{other} (수정종가)"),
    };
    println!(
        "{} 기준 금액 가중 수익률 ({currency}, 기록된 거래 기준)",
        report.as_of
    );
    for why in &report.missing {
        println!("계산할 수 없습니다: {why}");
    }
    if report.since_first_trade.is_some() || !report.years.is_empty() {
        let why = match report.index_why {
            Why::Chosen => "직접 지정했습니다",
            Why::Korea => "주식에 넣은 돈의 절반 넘게 한국 시장을 따릅니다",
            Why::Us => "주식에 넣은 돈의 절반 넘게 미국 시장을 따릅니다",
            Why::NoMajority => "한국이나 미국이 절반을 넘지 않아 기본값을 씁니다",
        };
        let converted = if report.index_symbol == US_INDEX && report.currency != "USD" {
            let rate = rate_symbol("USD", currency);
            format!(", 매일 {rate} 환율로 {currency} 환산")
        } else {
            String::new()
        };
        println!("비교 기준: {index}{converted} — {why}. --benchmark로 바꿀 수 있습니다.");
    }
    let periods = report
        .since_first_trade
        .iter()
        .map(|p| ("첫 거래 이후", p))
        .chain(report.years.iter().map(|p| (p.label.as_str(), p)))
        .chain(report.with_cash.iter().map(|p| ("대기 현금 포함", p)));
    for (label, p) in periods {
        let estimate = if p.estimate {
            "  추정: 체결가로 평가한 값이 있습니다"
        } else {
            ""
        };
        println!("{label}  ({}~{}, {}일){estimate}", p.from, p.to, p.days);
        let span = if p.yearly { "연 " } else { "기간 " };
        let rate = |n: Option<f64>| {
            n.map_or_else(
                || "수익률 없음".into(),
                |r| format!("{span}{:.2}%", r * 100.0),
            )
        };
        if let Some(gain) = p.gain {
            let estimate = if p.estimate { "  (추정)" } else { "" };
            println!(
                "  손익 {} {currency}  수익률 {}{estimate}",
                m(gain),
                rate(p.rate)
            );
            println!(
                "  시작 가치 {}  투입 {}  회수 {}  종료 가치 {}",
                m(p.start_value),
                m(p.put_in),
                m(p.taken_out),
                m(p.end_value)
            );
        }
        if let Some(v) = &p.index {
            let index_rate = if v.end_value < -0.005 {
                "기록된 금액을 모두 회수할 수 없음".into()
            } else {
                rate(v.rate)
            };
            println!(
                "  같은 돈을 {index}에 투자했다면: 손익 {}  {}  내 손익과 차이 {}",
                m(v.gain),
                index_rate,
                m(v.difference)
            );
        }
        for why in &p.missing {
            println!("  누락: {why}");
        }
    }
    for note in &report.notes {
        println!("참고: {note}");
    }
}

fn tax_text(report: &yhfolio::tax::Report, lang: crate::entry::Lang) {
    use yhfolio::tax::Totals;
    let t = |en: &'static str, ko: &'static str| lang.text(en, ko);
    println!(
        "{} — {}",
        t(
            "Korean capital-gains tax estimate, foreign-listed shares (won)",
            "해외 상장 주식 양도소득세 추정 (원)"
        ),
        report.year
    );
    match (report.first_in_first_out, report.moving_average) {
        (Some(fifo), Some(average)) => {
            type TotalRow = (&'static str, fn(Totals) -> i64);
            let totals: [TotalRow; 7] = [
                (t("Estimated tax", "추정 세액"), |v| v.tax),
                (t("Net gain", "순손익"), |v| v.net_gain),
                (t("Deduction used", "사용한 공제"), |v| {
                    v.deduction_used
                }),
                (t("Deduction unused", "남은 공제"), |v| {
                    v.deduction_unused
                }),
                (t("Taxable gain", "과세표준"), |v| v.taxable),
                (t("Income tax (20%)", "양도소득세(20%)"), |v| {
                    v.income_tax
                }),
                (t("Local tax (2%)", "지방소득세(2%)"), |v| v.local_tax),
            ];
            let differ = report.methods_differ();
            for (label, amount) in totals {
                if differ {
                    println!(
                        "{label}: {} {} / {} {}",
                        t("FIFO", "선입선출"),
                        won(amount(fifo)),
                        t("moving average", "이동평균"),
                        won(amount(average))
                    );
                } else {
                    println!("{label}: {}", won(amount(fifo)));
                }
            }
            if report.other_gain != 0 {
                println!(
                    "{}: {}",
                    t("Other reported gain", "별도로 입력한 손익"),
                    won(report.other_gain)
                );
            }
            if differ {
                println!(
                    "{}",
                    t(
                        "Check which cost method your broker uses.",
                        "증권사 자료에서 실제 적용 방식을 확인하세요."
                    )
                );
            }
        }
        _ => {
            for why in &report.missing {
                println!("{}: {why}", t("Cannot estimate", "계산할 수 없습니다"));
            }
        }
    }
    println!(
        "{}: {}",
        t("Accounts counted", "포함한 계좌"),
        report.accounts.join(", ")
    );
    println!(
        "{}",
        t(
            "Unlisted accounts are excluded. The ₩2,500,000 deduction is once per person.",
            "지정하지 않은 계좌는 빠집니다. 250만 원 공제는 한 사람당 한 번입니다."
        )
    );
    let mut grouped = std::collections::BTreeMap::<_, Vec<_>>::new();
    for row in &report.sales {
        grouped.entry(&row.account).or_default().push(row);
    }
    for (account, mut rows) in grouped {
        rows.sort_by_key(|row| &row.symbol);
        println!("{} — {account}", t("Sales", "매도 내역"));
        for row in rows {
            let gains = if row.fifo_gain != row.average_gain {
                format!(
                    "{} {} / {} {}",
                    t("FIFO gain", "선입선출 손익"),
                    won(row.fifo_gain),
                    t("moving-average gain", "이동평균 손익"),
                    won(row.average_gain)
                )
            } else {
                format!("{} {}", t("gain", "손익"), won(row.fifo_gain))
            };
            println!(
                "  {}  {} {}  {} {}  {gains}",
                row.symbol,
                t("sold", "매도"),
                (row.shares_sold * 10_000.0).round() / 10_000.0,
                t("proceeds", "매도 금액"),
                won(row.proceeds)
            );
        }
    }
    for line in &report.left_out {
        println!("{}: {line}", t("Left out", "제외"));
    }
    if !report.ask_broker.is_empty() {
        println!(
            "{}: {}",
            t(
                "Counted above, but an ETN's gain may be taxed as dividend income; ask your broker",
                "위 합계에 넣었지만 ETN 차익은 배당소득으로 과세될 수 있으니 증권사에 확인하세요"
            ),
            report.ask_broker.join(", ")
        );
    }
    if report.sold_funds {
        println!(
            "{}",
            t(
                yhfolio::tax::OTHER_FUNDS,
                "회사형이 아닌 펀드(신탁·조합형 등)의 차익도 배당소득으로 과세될 수 있습니다. 매도한 펀드는 증권사에 확인하세요."
            )
        );
    }
    for line in &report.settles_next_year {
        println!("{}: {line}", t("Settles next year", "다음 해 결제분"));
    }
    for note in &report.notes {
        println!("{}: {note}", t("Note", "참고"));
    }
    println!("{}", lang.text(&report.assumptions, "가정: 대주주가 아닌 한국 거주 개인 기준입니다. 한국 결제일로 귀속 연도를 정하며, 결제 전날 야후 종가를 기준환율 대신 씁니다. 거래소 체결일과 매매 수수료만 반영하며, 한국 공휴일은 1월 1일만 계산에 넣습니다. RIA 등 감면, 외국 납부세액, 배당은 제외합니다. 가족에게 증여받은 주식은 구분하지 않습니다(받은 지 1년 안에 팔면 증여자의 취득가액을 씁니다)."));
    println!(
        "{}",
        t(
            "An estimate, not advice or a tax filing.",
            "추정치입니다. 세무 자문이나 신고가 아닙니다."
        )
    );
}

fn beta(value: Option<f64>, lang: Lang) -> String {
    value.map_or_else(
        || lang.text("unknown", "미산출").into(),
        |n| format!("{n:.2}"),
    )
}

fn currency_digits(currency: &str) -> usize {
    match currency {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX"
        | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        "CLF" | "UYW" => 4,
        _ => 2,
    }
}

fn trim_fraction(text: &str) -> &str {
    if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    }
}

fn grouped(value: f64, digits: usize) -> String {
    let amount = format!("{:.digits$}", value.abs());
    let (whole, fraction) = amount.split_at(amount.find('.').unwrap_or(amount.len()));
    let mut result = String::new();
    if value < 0.0 && amount.bytes().any(|b| (b'1'..=b'9').contains(&b)) {
        result.push('-');
    }
    for (i, digit) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            result.push(',');
        }
        result.push(digit);
    }
    result.push_str(fraction);
    result
}

fn allocation_money(amount: f64, currency: &str, lang: Lang) -> String {
    let amount = grouped(amount, currency_digits(currency));
    let unit = match (lang, currency) {
        (Lang::Ko, "KRW") => "원",
        (Lang::Ko, "USD") => "달러",
        (Lang::Ko, "EUR") => "유로",
        (Lang::Ko, "JPY") => "엔",
        (Lang::Ko, "GBP") => "파운드",
        _ => return format!("{amount} {currency}"),
    };
    format!("{amount}{unit}")
}

fn quote_time(at: &str, lang: Lang) -> String {
    if matches!(lang, Lang::Ko)
        && let Ok(time) = chrono::DateTime::parse_from_rfc3339(at)
    {
        return time
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%d %H:%M:%S UTC")
            .to_string();
    }
    at.to_owned()
}

fn show_fx(rates: &[yhfolio::FxRate], lang: Lang) {
    for rate in rates {
        // A small rate reads better the other way round: 1 USD = 1331.97 KRW.
        let (from, to, value) = if rate.rate < 0.1 {
            (&rate.to, &rate.from, 1.0 / rate.rate)
        } else {
            (&rate.from, &rate.to, rate.rate)
        };
        let number = format!("{value:.4}");
        let amount = if from == "KRW" || to == "KRW" {
            trim_fraction(&number)
        } else {
            &number
        };
        let label = lang.text("Yahoo FX", "야후 환율");
        println!(
            "{label}: 1 {} = {} {} ({}, {})",
            from,
            amount,
            to,
            rate.yahoo_symbol,
            quote_time(&rate.at, lang)
        );
    }
}

fn market_state(state: &str, lang: Lang) -> &str {
    match state {
        "PRE" => lang.text("pre-market", "정규장 전"),
        "REGULAR" => lang.text("regular session", "정규장"),
        "POST" => lang.text("after-hours", "장 마감 후"),
        "CLOSED" => lang.text("closed", "장 마감"),
        _ => lang.text("unknown", "확인 불가"),
    }
}

impl Out {
    pub fn new(json: bool) -> Self {
        Self {
            json,
            warnings: Vec::new(),
            data: Map::new(),
        }
    }

    pub fn warn(&mut self, warning: &str) {
        if self.json {
            self.warnings.push(warning.to_owned());
        } else {
            eprintln!("warning: {warning}");
        }
    }

    pub fn progress(
        &mut self,
        rows: yhfolio::WriteProgressSnapshot,
        lang: crate::entry::Lang,
        command: &str,
    ) {
        let (attempted, confirmed) = (rows.attempted, rows.confirmed);
        if attempted == 0 {
            return;
        }
        self.data(
            "progress",
            json!({ "attempted":attempted, "confirmed":confirmed }),
        );
        let mut text = match lang {
            crate::entry::Lang::En => format!(
                "Entries sent: {attempted}. Confirmed in Yahoo: {confirmed}. Check the portfolio before retrying."
            ),
            crate::entry::Lang::Ko => format!(
                "전송한 내역 {attempted}건 중 야후에서 확인한 내역은 {confirmed}건입니다. 다시 시도하기 전에 포트폴리오를 확인하세요."
            ),
        };
        if matches!(command, "buy" | "sell" | "deposit" | "withdraw") {
            text.push_str(
                " The same command without --again skips existing entries. Never retry with --again.",
            );
        } else if matches!(command, "add" | "check" | "home") {
            text.push_str(lang.text(
                " Repeating the same import skips existing entries.",
                " 같은 파일을 다시 불러오면 이미 저장된 건은 건너뜁니다.",
            ));
        }
        if self.json {
            self.warnings.push(text);
        } else {
            eprintln!("{text}");
        }
    }

    pub fn warn_all(&mut self, warnings: &[String]) {
        for w in warnings {
            self.warn(w);
        }
    }

    pub fn data(&mut self, name: &str, value: impl Serialize) {
        if self.json {
            let value = serde_json::to_value(value).unwrap_or(Value::Null);
            self.data.insert(name.to_owned(), value);
        }
    }

    pub fn returns(&mut self, report: yhfolio::returns::Report) {
        if self.json {
            self.data("returns", report);
        } else if matches!(crate::entry::Lang::detect(), crate::entry::Lang::Ko) {
            returns_ko(&report);
        } else {
            for line in report.lines() {
                println!("{line}");
            }
        }
    }

    pub fn tax(&mut self, report: yhfolio::tax::Report) {
        if self.json {
            self.data("tax", report);
        } else {
            tax_text(&report, crate::entry::Lang::detect());
        }
    }

    fn allocation_warnings(&self, en: &[String], ko: &[String], lang: Lang) {
        let prefix = lang.text("warning", "주의");
        for warning in match lang {
            Lang::En => en,
            Lang::Ko => ko,
        } {
            eprintln!("{prefix}: {warning}");
        }
    }

    pub fn risk(&mut self, risk: yhfolio::Risk) {
        if self.json {
            self.warn_all(&risk.warnings);
            self.data("risk", risk);
            return;
        }
        let lang = Lang::detect();
        let t = |en, ko| lang.text(en, ko);
        self.allocation_warnings(&risk.warnings, &risk.warnings_ko, lang);
        let multiple = risk
            .holdings
            .iter()
            .chain(&risk.macro_holdings)
            .any(|h| h.multiple.is_some());
        let index = t("Benchmark", "비교 지수");
        let benchmark = &risk.benchmark;
        if risk.holdings.is_empty() && risk.excluded_macro_weight_percent.is_some() {
            println!(
                "{index} {benchmark} | {}",
                t("no stock beta", "주식 베타 없음")
            );
        } else {
            let weekly = beta(risk.beta, lang);
            let monthly = beta(risk.beta_monthly, lang);
            match lang {
                Lang::En => println!(
                    "{index} {benchmark} | beta {weekly} (2-year weekly) | {monthly} (5-year monthly)"
                ),
                Lang::Ko => println!(
                    "{index} {benchmark} | 베타 {weekly} (2년 주간) | {monthly} (5년 월간)"
                ),
            }
        }
        println!(
            "{}",
            lang.text(&risk.benchmark_reason.en, &risk.benchmark_reason.ko)
        );
        let money = |n| allocation_money(n, &risk.currency, lang);
        let digits = currency_digits(&risk.currency);
        let basis = t("Weight basis", "비중 계산 기준");
        let cash = t("cash", "현금");
        println!(
            "{basis}: {} | {cash} {}",
            money(risk.capital),
            money(risk.cash)
        );
        show_fx(&risk.fx, lang);
        if !risk.holdings.is_empty() || risk.excluded_macro_weight_percent.is_none() {
            let (weekly, monthly, unknown) = (
                risk.coverage_percent,
                risk.monthly_coverage_percent,
                risk.unknown_weight_percent,
            );
            match lang {
                Lang::En => println!(
                    "Holding value covered: {weekly:.1}% (5-year monthly {monthly:.1}%); unknown beta: {unknown:.1}% of weight basis."
                ),
                Lang::Ko => println!(
                    "보유액 중 베타를 구한 비율: 주간 {weekly:.1}% · 월간 {monthly:.1}% | 베타를 못 구한 금액: 기준 금액의 {unknown:.1}%"
                ),
            }
        }
        let columns = if multiple {
            t("  Multiple", "  배율")
        } else {
            ""
        };
        let headings = t(
            "Symbol  Weight  Beta  Monthly",
            "종목  비중  베타  월간 베타",
        );
        let end = t("Exposure  Method", "노출액  계산 방법");
        for (title, rows, names) in [
            (t("Holdings", "주식 보유 종목"), &risk.holdings, false),
            (
                t(
                    "Bonds, commodities, currencies, volatility and crypto",
                    "채권·원자재·통화·변동성·가상자산",
                ),
                &risk.macro_holdings,
                true,
            ),
        ] {
            if rows.is_empty() {
                continue;
            }
            println!("{title} — {headings}{columns}  {end}");
            for row in rows {
                let factor = if multiple {
                    format!(
                        "  {}",
                        row.multiple.map_or_else(|| "—".into(), |n| format!("{n}×"))
                    )
                } else {
                    String::new()
                };
                let label = if names {
                    row.name
                        .as_deref()
                        .map_or_else(|| row.symbol.clone(), |n| format!("{} ({n})", row.symbol))
                } else {
                    row.symbol.clone()
                };
                let (weekly, monthly) = if names && risk.excluded_macro_weight_percent.is_some() {
                    ("—".into(), "—".into())
                } else {
                    (beta(row.beta, lang), beta(row.beta_monthly, lang))
                };
                let method = lang.text(&row.text_method.en, &row.text_method.ko);
                println!(
                    "{label}  {:.1}%  {weekly}  {monthly}{factor}  {}  {method}",
                    row.weight_percent,
                    grouped(row.exposure, digits)
                );
            }
            if names && let Some(weight) = risk.excluded_macro_weight_percent {
                match lang {
                    Lang::En => println!(
                        "These holdings are excluded from beta: {weight:.1}% of the account."
                    ),
                    Lang::Ko => println!(
                        "계좌의 {weight:.1}%에 해당하는 이 상품들은 베타 계산에서 뺐습니다."
                    ),
                }
            }
        }
        for notice in &risk.notices {
            println!("{}", lang.text(&notice.en, &notice.ko));
        }
        if !risk.exposure.is_empty() {
            let caption = t("Exposure by underlying", "기초자산별 노출");
            println!("{caption} ({}):", risk.currency);
            for row in &risk.exposure {
                println!(
                    "{}  {}  {:.1}%",
                    row.symbol,
                    grouped(row.value, digits),
                    row.weight_percent
                );
            }
        }
        if let Some(value) = risk.drop_value {
            let percent = risk.drop_percent;
            let amount = money(value.abs());
            match lang {
                Lang::En => {
                    let scope = if risk.excluded_macro_weight_percent.is_some() {
                        " (stocks only)"
                    } else {
                        ""
                    };
                    let outcome = if value < 0.0 {
                        format!("about {amount} loss")
                    } else if value > 0.0 {
                        format!("about {amount} gain")
                    } else {
                        "no change".into()
                    };
                    println!(
                        "Benchmark down {percent}%{scope}: {outcome} (calculation, not a forecast)."
                    );
                }
                Lang::Ko => {
                    let scope = if risk.excluded_macro_weight_percent.is_some() {
                        "주식 부분에서"
                    } else {
                        "계좌에서"
                    };
                    let outcome = if value < 0.0 {
                        format!("약 {amount} 손실입니다.")
                    } else if value > 0.0 {
                        format!("약 {amount} 이익입니다.")
                    } else {
                        "손익 변동은 없습니다.".into()
                    };
                    println!(
                        "지수가 {percent}% 내리면 {scope} {outcome} 실제 손익을 예측한 값은 아닙니다."
                    );
                }
            }
        }
        println!(
            "{}",
            t(
                "Beta uses local-currency returns and excludes exchange-rate moves.",
                "베타는 종목이나 기초자산의 현지 통화 수익률로 계산합니다. 환율 변동은 반영하지 않습니다."
            )
        );
        if !risk.to_confirm.is_empty() {
            println!("{}", t("To confirm:", "확인할 종목:"));
            for item in &risk.to_confirm {
                let question = lang.text(&item.question, &item.question_ko);
                println!("  {} {:.1}% — {question}", item.symbol, item.weight_percent);
            }
        }
    }

    pub fn rebalance(&mut self, plan: yhfolio::Rebalance) {
        if self.json {
            self.warn_all(&plan.warnings);
            self.data("rebalance", plan);
            return;
        }
        let lang = Lang::detect();
        let t = |en, ko| lang.text(en, ko);
        self.allocation_warnings(&plan.warnings, &plan.warnings_ko, lang);
        let money = |n| allocation_money(n, &plan.currency, lang);
        let basis = match plan.basis {
            yhfolio::TargetBasis::ValueWeight => t("Value weight targets", "평가액 비중 기준"),
            yhfolio::TargetBasis::Exposure => {
                t("Underlying exposure targets", "기초자산 노출 기준")
            }
        };
        let capital = t("capital", "기준 금액");
        println!(
            "{basis} | {} | {capital} {}",
            plan.portfolio,
            money(plan.capital)
        );
        show_fx(&plan.fx, lang);
        for note in &plan.notices {
            println!("{}", lang.text(&note.en, &note.ko));
        }
        for target in &plan.targets {
            let (symbol, now, goal, after) = (
                &target.symbol,
                target.now_percent,
                target.target_percent,
                target.after_percent,
            );
            match lang {
                Lang::En => println!(
                    "{symbol}: now {now:.2}% → target {goal:.2}% (after trades {after:.2}%)"
                ),
                Lang::Ko => {
                    println!("{symbol}: 현재 {now:.2}% → 목표 {goal:.2}% (거래 후 {after:.2}%)")
                }
            }
            for row in &target.trades {
                let multiple = row
                    .multiple
                    .map_or_else(String::new, |n| format!(" ({n}×)"));
                let shares = format!("{:.8}", row.shares);
                let shares = trim_fraction(&shares);
                let symbol = &row.symbol;
                let amount = money(row.money);
                let at = quote_time(&row.quote_at, lang);
                let state = market_state(row.market_state, lang);
                let reply = if row.as_you_said {
                    t(" — as you said", " · 말씀하신 값 반영")
                } else {
                    ""
                };
                match lang {
                    Lang::En => println!(
                        "  {} {shares} {symbol}{multiple}: {amount} (quote {at}, market {state}){reply}",
                        row.side
                    ),
                    Lang::Ko => {
                        let action = match row.side {
                            "buy" => "매수",
                            "sell" => "매도",
                            _ => "거래 없음",
                        };
                        println!(
                            "  {symbol}{multiple} {shares}주 {action}: {amount} (시세 {at}, {state}){reply}"
                        );
                    }
                }
            }
        }
        match lang {
            Lang::En => println!("Cash left: {} (before fees)", money(plan.cash_left)),
            Lang::Ko => println!("거래 후 현금: {} (수수료 반영 전)", money(plan.cash_left)),
        }
        println!(
            "{}",
            t(
                "Calculation only: no Yahoo changes and no broker order.",
                "수량만 계산했습니다. 야후에 기록하거나 증권사에 주문하지 않았습니다."
            )
        );
    }

    /// Prints the error, or with --json the whole document.
    pub fn finish(self, ran: &Ran, error: Option<&Error>) {
        if !self.json {
            if let Some(error) = error {
                eprintln!("yhfolio: {error}");
            }
            return;
        }
        let entered = matches!(error, Some(Error::SharesDiffer(_)));
        let sent = ran.changes_sent > 0;
        let changed = match (sent, error) {
            (false, _) => json!(false),
            (true, None) => json!(true),
            (true, Some(_)) if entered => json!(true),
            (true, Some(_)) => json!("unknown"),
        };
        let note = ran.apply.map(|apply| match (apply, sent, error) {
            (false, _, None) => "preview: nothing was written",
            (_, false, Some(_)) => "nothing was written",
            (false, true, Some(_)) | (true, true, Some(_)) if !entered => {
                "a change was sent and is not confirmed: read the portfolio before any new try"
            }
            (true, false, None) => "there was nothing to write; nothing was written",
            (true, true, None) => "written to Yahoo and read back",
            _ => "written to Yahoo and read back; see the error",
        });
        let document = json!({
            "ok": error.is_none(),
            "command": ran.command,
            "profile": ran.profile,
            "mode": match ran.apply { None => "read", Some(false) => "preview", Some(true) => "apply" },
            "yahoo_changed": changed,
            "note": note,
            "data": self.data,
            "warnings": self.warnings,
            "error": error.map(|e| json!({"code": e.code(), "message": e.to_string()})),
        });
        println!("{document}");
    }
}

pub(crate) fn allocation_error_ko(error: &Error) -> String {
    let Error::Other(raw) = error else {
        return crate::home::error_ko(error);
    };
    for (needle, message) in [
        (
            "--drop must be",
            "하락률은 --drop에 0부터 100까지 입력하세요.",
        ),
        (
            "specify portfolio IDs or --all",
            "포트폴리오를 직접 지정하거나 --all을 쓰세요. 둘을 함께 쓸 수 없습니다.",
        ),
        (
            "net value must be positive",
            "기준 금액이 0 이하입니다. --capital에 양수를 지정하세요.",
        ),
        (
            "--target",
            "--target 종목=비중 형식으로 목표 비중을 입력하세요.",
        ),
        (
            "specify one finite target",
            "종목마다 목표 비중을 숫자로 한 번만 지정하세요.",
        ),
        (
            "requires a short position",
            "목표에 도달하려면 공매도가 필요합니다. 거래할 상품을 직접 지정하세요.",
        ),
        (
            "is an index.",
            "지수는 직접 거래할 수 없습니다. 거래할 상품의 종목 코드를 지정하세요.",
        ),
        (
            "in more than one target",
            "같은 종목을 여러 번 지정했습니다. 기초자산과 상품 중 하나만 쓰세요.",
        ),
        (
            "has no Yahoo quote",
            "야후 시세가 없어 수량을 계산할 수 없습니다.",
        ),
        (
            "fresh dated Yahoo quote",
            "시세와 시세 시각이 확인된 종목만 수량을 계산할 수 있습니다.",
        ),
        (
            "dated exchange rate",
            "야후에서 환율과 시각을 확인하지 못했습니다.",
        ),
        (
            "unknown currency",
            "통화를 확인하지 못해 금액을 환산할 수 없습니다.",
        ),
        (
            "No unique portfolio",
            "포트폴리오를 하나로 정할 수 없습니다. yhfolio list에서 ID를 확인하세요.",
        ),
        (
            "no investment portfolios",
            "선택한 투자 포트폴리오가 없습니다. yhfolio list에서 확인하세요.",
        ),
        (
            "is a watchlist",
            "관심 종목 목록은 투자 포트폴리오가 아닙니다.",
        ),
        (
            "is not a Yahoo symbol",
            "야후 종목 코드를 확인하세요. 거래소 접미사가 필요할 수 있습니다.",
        ),
        (
            "cyclic underlying settings",
            "기초자산 설정이 서로를 가리킵니다. 종목별 기초자산을 확인하세요.",
        ),
        ("invalid share count", "보유 수량을 확인하지 못했습니다."),
        (
            "neither a quote nor a position value",
            "야후에서 시세와 평가액을 받지 못해 계좌 가치를 계산할 수 없습니다.",
        ),
        ("no currency", "야후에서 통화 정보를 확인하지 못했습니다."),
        (
            "beta must be finite",
            "베타와 배율은 숫자로 입력하세요. 배율은 0일 수 없으며 기초자산은 다른 종목이어야 합니다.",
        ),
    ] {
        if raw.contains(needle) {
            return message.into();
        }
    }
    if let Some((symbol, others)) = raw.split_once(" is held through ")
        && let Some((held, _)) = others.split_once(". Choose which holding")
    {
        return format!(
            "{symbol}를 {held}(으)로 보유하고 있습니다. 거래할 종목을 하나 지정하세요."
        );
    }
    if raw.contains("config.json") || raw.contains("accounts.json") {
        return crate::home::error_ko(error);
    }
    "계산을 마치지 못했습니다. 입력값과 야후 파이낸스 연결을 확인하세요.".into()
}

/// The document for a command line that could not be read.
pub fn usage_error(message: &str) {
    println!(
        "{}",
        json!({"ok": false, "command": null, "profile": null, "mode": null, "yahoo_changed": false,
            "note": "nothing was written", "data": {}, "warnings": [],
            "error": {"code": "usage", "message": message}})
    );
}
