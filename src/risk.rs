//! Stock beta, covered value, and an arithmetic benchmark-drop scenario.
use crate::{
    Assumptions, Config, FundAssumption, Result, Session,
    market::{self, AssetKind, Fit, FxRate, Instrument, Interval, Market, MarketText},
    returns::Region,
};
use chrono::Utc;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Default)]
pub struct RiskOptions<'a> {
    pub portfolios: &'a [String],
    pub all: bool,
    pub benchmark: Option<&'a str>,
    pub capital: Option<f64>,
    pub drop_percent: Option<f64>,
    pub include_macro: bool,
}

#[derive(Serialize)]
pub struct Risk {
    pub portfolios: Vec<String>,
    pub benchmark: String,
    pub currency: String,
    pub cash: f64,
    pub capital: f64,
    pub beta: Option<f64>,
    pub beta_monthly: Option<f64>,
    pub coverage_percent: f64,
    pub monthly_coverage_percent: f64,
    pub unknown_weight_percent: f64,
    pub drop_percent: f64,
    pub drop_value: Option<f64>,
    pub holdings: Vec<HoldingRisk>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub macro_holdings: Vec<HoldingRisk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub excluded_macro_weight_percent: Option<f64>,
    pub exposure: Vec<Exposure>,
    pub fx: Vec<FxRate>,
    pub notes: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to_confirm: Vec<Confirmation>,
    #[serde(skip_serializing)]
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub warnings_ko: Vec<String>,
    #[serde(skip)]
    pub benchmark_reason: MarketText,
    #[serde(skip)]
    pub notices: Vec<MarketText>,
}

#[derive(Serialize)]
pub struct HoldingRisk {
    pub symbol: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub value: f64,
    pub weight_percent: f64,
    pub beta: Option<f64>,
    pub beta_monthly: Option<f64>,
    pub method: String,
    #[serde(skip)]
    pub text_method: MarketText,
    pub exposure: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiple: Option<f64>,
}

#[derive(Serialize)]
pub struct Exposure {
    pub symbol: String,
    pub value: f64,
    pub weight_percent: f64,
}

#[derive(Serialize)]
pub struct Confirmation {
    pub symbol: String,
    pub name: Option<String>,
    pub weight_percent: f64,
    pub assumption: String,
    pub reason: &'static str,
    pub question: String,
    pub question_ko: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposal: Option<FundAssumption>,
    pub possible_beta_change: f64,
}

#[derive(Clone, Copy)]
enum Alternative {
    Measured(f64),
    Excluded,
    Uncovered,
}

struct Doubt {
    alternative: Alternative,
    reason: &'static str,
    question: String,
    question_ko: String,
    proposal: Option<FundAssumption>,
}

struct Beta {
    value: Option<f64>,
    monthly: Option<f64>,
    method: String,
    text_method: MarketText,
}

impl Beta {
    fn unknown() -> Self {
        Self {
            value: None,
            monthly: None,
            method: "unknown".into(),
            text_method: MarketText::new("No beta", "산출 불가"),
        }
    }
}

fn proxy_for(sector: &str) -> Option<&'static str> {
    match sector.to_ascii_lowercase().as_str() {
        "communication services" | "communication-services" => Some("XLC"),
        "consumer cyclical" | "consumer-cyclical" | "consumer discretionary" => Some("XLY"),
        "consumer defensive" | "consumer-defensive" | "consumer staples" => Some("XLP"),
        "energy" => Some("XLE"),
        "financial services" | "financial-services" | "financials" => Some("XLF"),
        "healthcare" | "health care" => Some("XLV"),
        "industrials" => Some("XLI"),
        "basic materials" | "basic-materials" | "materials" => Some("XLB"),
        "real estate" | "real-estate" => Some("XLRE"),
        "technology" => Some("XLK"),
        "utilities" => Some("XLU"),
        _ => None,
    }
}

fn estimate(own: Option<Fit>, proxy: Option<(f64, &str)>) -> (Option<f64>, String) {
    match (own.filter(|fit| fit.n >= 20), proxy) {
        (Some(fit), Some((proxy, symbol))) => {
            let weight = 0.35_f64.powi(2) / (0.35_f64.powi(2) + fit.se.powi(2));
            (
                Some(weight * fit.slope + (1.0 - weight) * proxy),
                format!("estimate: own ({}) blended with {symbol}", fit.n),
            )
        }
        (None, Some((proxy, symbol))) => (Some(proxy), format!("estimate: proxy {symbol}")),
        (Some(fit), None) => (
            Some(fit.slope),
            format!("estimate: own ({}) only; no usable proxy", fit.n),
        ),
        (None, None) => (None, "unknown".into()),
    }
}

fn beta(
    market: &mut Market<'_>,
    config: &Config,
    chain: &[(String, Instrument)],
    benchmark: &str,
) -> Result<Beta> {
    let Some((ticker, model)) = chain.first() else {
        return Ok(Beta::unknown());
    };
    if let Some(value) = config.symbols.get(ticker).and_then(|s| s.beta) {
        return Ok(Beta {
            value: Some(value),
            monthly: Some(value),
            method: "settings".into(),
            text_method: MarketText::new("From settings", "설정값"),
        });
    }
    if chain.len() > 1 {
        let inner = beta(market, config, &chain[1..], benchmark)?;
        let reference = if model.factor == 1.0 {
            model.underlying.clone()
        } else {
            format!("{} × {}", model.underlying, model.factor)
        };
        return Ok(Beta {
            text_method: MarketText::new(
                format!("{reference}, {}", inner.text_method.en),
                format!("{reference}, {}", inner.text_method.ko),
            ),
            value: inner.value.map(|b| b * model.factor),
            monthly: inner.monthly.map(|b| b * model.factor),
            method: if model.factor == 1.0 {
                format!("tracks {} ({})", model.underlying, inner.method)
            } else {
                format!(
                    "underlying {} × {} ({})",
                    model.underlying, model.factor, inner.method
                )
            },
        });
    }
    market.load(ticker)?;
    let monthly = market
        .fit(ticker, benchmark, 60, Interval::Month)
        .filter(|f| f.n >= 60)
        .map(|f| f.slope);
    let weekly = market.fit(ticker, benchmark, 24, Interval::Week);
    if let Some(weekly) = weekly.filter(|f| f.n >= 104) {
        return Ok(Beta {
            value: Some(weekly.slope),
            monthly,
            method: "2-year weekly".into(),
            text_method: MarketText::new("2-year weekly", "2년 주간"),
        });
    }
    let own = if market.get(ticker).and_then(|c| c.market.as_deref())
        == market.get(benchmark).and_then(|c| c.market.as_deref())
    {
        market.fit(ticker, benchmark, 24, Interval::Day)
    } else {
        weekly
    };
    let configured = config.symbols.get(ticker).and_then(|s| s.proxy.clone());
    let proxy_name = match configured {
        Some(proxy) => Some(proxy),
        None => market
            .sector(ticker)?
            .as_deref()
            .and_then(proxy_for)
            .map(str::to_owned),
    };
    let proxy = if let Some(proxy) = proxy_name.as_deref().filter(|p| *p != ticker) {
        market.load(proxy)?;
        market
            .fit(proxy, benchmark, 24, Interval::Week)
            .filter(|f| f.n >= 20)
            .or_else(|| {
                market
                    .fit(proxy, benchmark, 24, Interval::Day)
                    .filter(|f| f.n >= 20)
            })
            .map(|f| (f.slope, proxy))
    } else {
        None
    };
    let (value, method) = estimate(own, proxy);
    let text_method = if value.is_none() {
        MarketText::new("No beta", "산출 불가")
    } else if proxy.is_some() && own.is_none_or(|fit| fit.n < 20) {
        MarketText::new(
            "Estimate: based on a similar investment",
            "추정: 유사 상품 수익률 사용",
        )
    } else {
        MarketText::new("Estimate: limited price history", "추정: 가격 이력이 짧음")
    };
    Ok(Beta {
        value,
        monthly,
        method,
        text_method,
    })
}

fn fund_doubt(
    market: &mut Market<'_>,
    holding: &HoldingRisk,
    chain: &[(String, Instrument)],
    benchmark: &str,
) -> Result<Option<Doubt>> {
    let ticker = &holding.symbol;
    if chain.len() > 1 || !market.is_fund(ticker) || market::funds().any(|(s, _, _, _)| s == ticker)
    {
        return Ok(None);
    }
    let name = holding.name.as_deref().unwrap_or("");
    let listing = market.get(ticker);
    let region = Region::of(
        ticker,
        listing.and_then(|c| c.market.as_deref()),
        listing.is_some_and(|c| c.korea),
    );
    let benchmark_region = match benchmark {
        "^GSPC" => Region::Us,
        "^KS11" => Region::Korea,
        other => Region::of(
            other,
            market.get(other).and_then(|c| c.market.as_deref()),
            false,
        ),
    };
    let hinted =
        market::fund_hint(name, region == Region::Korea).filter(|hint| hint.ticker != ticker);
    let multiple = market::name_multiple(name).unwrap_or(1.0);
    let upper = name.to_uppercase();
    let name_points_abroad = region == Region::Korea
        && [
            "미국",
            "글로벌",
            "해외",
            "NIKKEI",
            "FTSE",
            "STOXX",
            "HANG SENG",
        ]
        .iter()
        .any(|hint| upper.contains(hint))
        || upper.contains("MSCI WORLD")
        || upper.contains("MSCI ACWI");
    let other_market = region != benchmark_region
        || region == Region::Other
            && listing
                .and_then(|c| c.market.as_deref())
                .zip(market.get(benchmark).and_then(|c| c.market.as_deref()))
                .is_some_and(|(a, b)| a != b);
    let cross_market = region != Region::Us
        && (name_points_abroad
            || hinted.is_some_and(|hint| {
                Region::of(hint.ticker, Some("America/New_York"), false) != region
            })
            || holding.beta.is_some() && other_market);
    let multiplier_doubt = multiple != 1.0;
    if !multiplier_doubt && !cross_market {
        return Ok(None);
    }
    let mut alternative = Alternative::Uncovered;
    if let Some(hint) = hinted {
        market.load(hint.ticker)?;
        if let Some(fit) = market
            .fit(hint.ticker, benchmark, 24, Interval::Week)
            .filter(|fit| fit.n >= 20)
        {
            // Use the named market's measured sensitivity to decide whether it is worth asking
            // even when the holding and reference do not agree enough to offer a specific answer.
            alternative = Alternative::Measured(fit.slope * multiple);
        }
        let period = if market.get(ticker).and_then(|c| c.market.as_deref())
            == market.get(hint.ticker).and_then(|c| c.market.as_deref())
        {
            Interval::Day
        } else {
            Interval::Week
        };
        // This is a broad reference for a question, not an exact index match. Require
        // the observed sign, a slope near the stated multiple, and a clear relationship.
        if market
            .fit(ticker, hint.ticker, 12, period)
            .is_some_and(|fit| {
                fit.n >= 20
                    && (fit.slope - multiple).abs() <= 0.25 * multiple.abs()
                    && fit.slope.abs() >= 3.0 * fit.se
            })
        {
            let proposal = Some(FundAssumption {
                underlying: Some(hint.ticker.into()),
                multiple: (multiple != 1.0).then_some(multiple),
                kind: Some(AssetKind::Stock),
                beta: None,
            });
            let (question, question_ko) = proposed_question(hint, multiple);
            return Ok(Some(Doubt {
                alternative,
                proposal,
                question,
                question_ko,
                reason: "The fund's name and returns are consistent with this reference.",
            }));
        }
    }
    let (question, question_ko) = if multiplier_doubt {
        (
            "What does this fund track, and by how many times?",
            "이 펀드는 무엇을 몇 배로 따라가나요?",
        )
    } else {
        ("What does this fund track?", "이 펀드는 무엇을 따라가나요?")
    };
    Ok(Some(Doubt {
        alternative,
        proposal: None,
        reason: "The name or listing does not establish what this fund tracks.",
        question: question.into(),
        question_ko: question_ko.into(),
    }))
}

fn proposed_question(hint: market::FundHint, multiple: f64) -> (String, String) {
    let market::FundHint { ticker, en, ko } = hint;
    if multiple == 1.0 {
        return (
            format!("Looks like it follows {en}. Use {ticker}?"),
            format!("{ko}를 따라가는 펀드로 보입니다. {ticker}를 기준으로 계산할까요?"),
        );
    }
    let times = match multiple {
        2.0 => "twice".into(),
        3.0 => "three times".into(),
        n => format!("{n} times"),
    };
    let direction = if multiple < 0.0 {
        "반대 방향으로 "
    } else {
        ""
    };
    let magnitude = multiple.abs();
    (
        format!("Looks like {times} the daily move of {en}. Use {ticker} × {multiple}?"),
        format!(
            "{ko}의 하루 등락률을 {direction}{magnitude}배 따라가는 것으로 보입니다. {ticker} × {multiple}를 기준으로 계산할까요?"
        ),
    )
}

fn beta_effect(
    row: &HoldingRisk,
    alternative: Alternative,
    known: f64,
    covered: f64,
    capital: f64,
) -> f64 {
    let current = row.beta.map(|b| row.value * b);
    let candidate = match alternative {
        Alternative::Measured(b) => Some(row.value * b),
        Alternative::Excluded => Some(0.0),
        Alternative::Uncovered => None,
    };
    let delta = candidate.unwrap_or(0.0) - current.unwrap_or(0.0);
    let revised_covered = covered
        + match (current, candidate) {
            (Some(_), None) => -row.value,
            (None, Some(_)) => row.value,
            _ => 0.0,
        };
    // If one scenario has no covered value, compare the measured contribution to
    // account value without assigning a beta to the uncovered holding or scenario.
    if covered <= 0.0 || revised_covered <= capital * 1e-12 {
        (delta / capital).abs()
    } else {
        ((known + delta) / revised_covered - known / covered).abs()
    }
}

pub(crate) fn run(
    session: &mut Session,
    options: RiskOptions<'_>,
    assumptions: &Assumptions,
) -> Result<Risk> {
    let drop_percent = options.drop_percent.unwrap_or(10.0);
    if !drop_percent.is_finite() || !(0.0..=100.0).contains(&drop_percent) {
        return Err("--drop must be a percent between 0 and 100".into());
    }
    if options.all && !options.portfolios.is_empty() {
        return Err("specify portfolio IDs or --all, not both".into());
    }
    let benchmark = options.benchmark.map(market::symbol).transpose()?;
    let (config, assumptions) = session.config.with_assumptions(assumptions)?;
    let config = &config;
    let mut balances = Vec::new();
    for p in market::portfolios(session, options.portfolios, options.all)? {
        balances.push(session.balance_from(p, None)?);
    }
    let mut market = Market::new(&session.client, Utc::now().date_naive());
    let tickers = balances
        .iter()
        .flat_map(|b| b.shares.keys().map(|s| market::symbol(s)))
        .collect::<Result<std::collections::BTreeSet<_>>>()?;
    market.classify(config, &tickers)?;
    let mut needs = std::collections::BTreeSet::new();
    for ticker in &tickers {
        if (market.kind(ticker) != AssetKind::Macro || options.include_macro)
            && config.symbols.get(ticker).and_then(|s| s.beta).is_none()
        {
            needs.insert(ticker.clone());
            let bound = config
                .symbols
                .get(ticker)
                .and_then(|s| s.underlying.as_deref())
                .or_else(|| {
                    market::funds()
                        .find(|(s, _, _, _)| *s == ticker)
                        .map(|(_, _, u, _)| u)
                });
            if let Some(underlying) = bound {
                needs.insert(underlying.to_owned());
            }
        }
    }
    if let Some(benchmark) = benchmark.as_ref().filter(|_| !needs.is_empty()) {
        needs.insert(benchmark.clone());
    }
    let measure = !needs.is_empty();
    market.load_many(needs, true)?;
    let book = market::book(&mut market, &balances)?;
    let capital = book.denominator(options.capital)?;
    let weight = |value| 100.0 * value / capital;
    let gross = book.holdings.values().map(|h| h.value.abs()).sum::<f64>();
    let mut chains = BTreeMap::new();
    let (mut us, mut kr, mut stock) = (0.0, 0.0, 0.0);
    for (ticker, holding) in &book.holdings {
        let kind = market.kind(ticker);
        let chain = market.chain(
            config,
            ticker,
            kind != AssetKind::Macro || options.include_macro,
        )?;
        let underlying = &chain.last().unwrap().0;
        if kind == AssetKind::Stock {
            let value = holding.value.abs();
            stock += value;
            let listing = market.get(underlying).and_then(|c| c.market.as_deref());
            match Region::of(underlying, listing, underlying == ticker && holding.korea) {
                Region::Korea => kr += value,
                Region::Us => us += value,
                Region::Other | Region::NotStock => {}
            }
        }
        chains.insert(ticker.clone(), chain);
    }
    let (benchmark, benchmark_reason) = if let Some(benchmark) = benchmark {
        (
            benchmark,
            MarketText::new(
                "Benchmark choice: supplied with --benchmark.",
                "비교 지수는 --benchmark로 지정했습니다.",
            ),
        )
    } else {
        match Region::majority(kr, us, stock) {
            Some(Region::Korea) => (
                "^KS11".into(),
                MarketText::new(
                    "Benchmark choice: more than half of the invested stock value tracks the Korean market.",
                    "주식 평가액에서 한국 시장을 따르는 비중이 절반을 넘어 코스피와 비교합니다.",
                ),
            ),
            Some(Region::Us) => (
                "^GSPC".into(),
                MarketText::new(
                    "Benchmark choice: more than half of the invested stock value tracks the US market.",
                    "주식 평가액에서 미국 시장을 따르는 비중이 절반을 넘어 S&P 500과 비교합니다.",
                ),
            ),
            _ => (
                "^GSPC".into(),
                MarketText::new(
                    "Benchmark choice: no US or Korean majority by underlying stock value; using the S&P 500 default.",
                    "한국과 미국 어느 쪽도 주식 평가액의 절반을 넘지 않아 기본값인 S&P 500과 비교합니다.",
                ),
            ),
        }
    };
    if measure {
        market.load(&benchmark)?;
    }
    let mut holdings = Vec::new();
    let mut macro_holdings = Vec::new();
    let mut doubts = Vec::new();
    let mut included = false;
    let mut exposure = BTreeMap::<String, f64>::new();
    let (mut known, mut known_monthly, mut unknown_net, mut unknown_monthly_net) =
        (0.0, 0.0, 0.0, 0.0);
    let (mut unknown, mut unknown_monthly, mut macro_net, mut macro_gross) = (0.0, 0.0, 0.0, 0.0);
    let mut notices = Vec::new();
    let mut notes = vec![
        benchmark_reason.en.clone(),
        "Returns use the currency of the measured holding or its reference; exchange-rate moves are not included.".into(),
    ];
    for (ticker, holding) in &book.holdings {
        let kind = market.kind(ticker);
        let excluded = kind == AssetKind::Macro && !options.include_macro;
        let chain = &chains[ticker];
        let model = &chain[0].1;
        if let Some(note) = &model.note {
            notes.push(note.en.clone());
            notices.push(note.clone());
        }
        let value = holding.value;
        let factor = chain.iter().map(|(_, model)| model.factor).product::<f64>();
        let notional = value * factor;
        let underlying = &chain.last().unwrap().0;
        *exposure.entry(underlying.clone()).or_default() += notional;
        let measured = if excluded {
            macro_net += value;
            macro_gross += value.abs();
            Beta {
                value: None,
                monthly: None,
                method: "excluded".into(),
                text_method: MarketText::new("Excluded from beta", "베타 계산에서 제외"),
            }
        } else {
            included = true;
            let mut measured = beta(&mut market, config, chain, &benchmark)?;
            if model.note.is_some()
                && model.underlying == *ticker
                && measured.value.is_some()
                && measured.method != "settings"
            {
                measured.method.push_str("; own chart");
            }
            if let Some(b) = measured.value {
                known += b * value;
            } else {
                unknown_net += value;
                unknown += value.abs();
            }
            if let Some(b) = measured.monthly {
                known_monthly += b * value;
            } else {
                unknown_monthly_net += value;
                unknown_monthly += value.abs();
            }
            measured
        };
        let mut row = HoldingRisk {
            symbol: ticker.clone(),
            name: market.name(ticker).map(str::to_owned),
            value,
            weight_percent: weight(value),
            beta: measured.value,
            beta_monthly: measured.monthly,
            method: measured.method,
            text_method: measured.text_method,
            exposure: notional,
            multiple: model.multiple,
        };
        if chain
            .iter()
            .any(|(symbol, _)| assumptions.contains_key(symbol))
        {
            row.method.push_str("; as you said");
            row.text_method.en.push_str("; as you said");
            row.text_method.ko.push_str(" · 말씀하신 값 반영");
        }
        if let Some(item) = assumptions.get(ticker)
            && !excluded
        {
            if let Some(note) = market.assumption_note(ticker, model, item)? {
                notes.push(note.en.clone());
                notices.push(note);
            }
            if let Some(supplied) = item.beta {
                market.load_many([ticker.clone(), benchmark.clone()], true)?;
                if let Some(fit) =
                    market
                        .fit(ticker, &benchmark, 24, Interval::Week)
                        .filter(|fit| {
                            fit.n >= 20 && (fit.slope - supplied).abs() > (2.0 * fit.se).max(0.3)
                        })
                {
                    let note = MarketText::new(
                        format!(
                            "{ticker}: observed weekly beta vs {benchmark} is {:.2}, not {supplied:.2}; kept the assumption as you said.",
                            fit.slope
                        ),
                        format!(
                            "{ticker}: {benchmark} 대비 실제 주간 베타는 {:.2}입니다. 계산에는 말씀하신 {supplied:.2}를 썼습니다.",
                            fit.slope
                        ),
                    );
                    notes.push(note.en.clone());
                    notices.push(note);
                }
            }
        }
        if !excluded
            && !config
                .symbols
                .get(ticker)
                .is_some_and(crate::SymbolSettings::has_details)
        {
            if let Some(doubt) = fund_doubt(&mut market, &row, chain, &benchmark)? {
                doubts.push((ticker.clone(), doubt));
            } else if !options.include_macro && market.kind_uncertain(ticker) && row.beta.is_some()
            {
                doubts.push((
                    ticker.clone(),
                    Doubt {
                        alternative: Alternative::Excluded,
                        reason: "Yahoo did not identify the investment type; treated as stock.",
                        question: "Does this investment hold stocks?".into(),
                        question_ko: "이 상품은 주식에 투자하나요?".into(),
                        proposal: None,
                    },
                ));
            }
        }
        if kind == AssetKind::Macro {
            macro_holdings.push(row);
        } else {
            holdings.push(row);
        }
    }
    let beta_gross = (gross - macro_gross).max(0.0);
    let coverage = |uncovered: f64| {
        if beta_gross > 0.0 {
            100.0 * (1.0_f64 - uncovered / beta_gross).clamp(0.0, 1.0)
        } else if gross == 0.0 {
            100.0
        } else {
            0.0
        }
    };
    let total = |sum, unknown_net, unknown_gross| {
        let covered_capital = capital - unknown_net;
        (covered_capital > 0.0 && (unknown_gross < beta_gross || gross == 0.0))
            .then_some(sum / covered_capital)
    };
    let beta = total(known, unknown_net, unknown);
    let beta_monthly = total(known_monthly, unknown_monthly_net, unknown_monthly);
    let rows: BTreeMap<_, _> = holdings
        .iter()
        .chain(&macro_holdings)
        .map(|row| (row.symbol.as_str(), row))
        .collect();
    let mut candidates: Vec<_> = doubts
        .into_iter()
        .filter_map(|(ticker, doubt)| {
            let row = rows[ticker.as_str()];
            let effect =
                |alternative| beta_effect(row, alternative, known, capital - unknown_net, capital);
            let change = if matches!(doubt.alternative, Alternative::Measured(_)) {
                effect(doubt.alternative).max(effect(Alternative::Uncovered))
            } else {
                effect(doubt.alternative)
            };
            (change.is_finite() && change >= 0.05).then(|| Confirmation {
                symbol: ticker,
                name: row.name.clone(),
                weight_percent: row.weight_percent,
                assumption: row
                    .beta
                    .map_or_else(|| "beta unknown".into(), |b| format!("beta {b:.2}")),
                reason: doubt.reason,
                question: doubt.question,
                question_ko: doubt.question_ko,
                proposal: doubt.proposal,
                possible_beta_change: change,
            })
        })
        .collect();
    candidates.sort_by(|a, b| {
        b.possible_beta_change
            .total_cmp(&a.possible_beta_change)
            .then_with(|| a.symbol.cmp(&b.symbol))
    });
    let mut asked = std::collections::BTreeSet::new();
    let to_confirm = candidates
        .into_iter()
        .filter(|row| asked.insert(row.symbol.clone()))
        .take(3)
        .collect();
    if macro_gross > 0.0 {
        notes.push(format!(
            "Bonds, commodities and crypto are left out of the beta: {:.1}% of the account.",
            weight(macro_net)
        ));
        if !included {
            notes.push("No stock holdings: there is no stock beta to report.".into());
        }
        notes.push(format!("A {drop_percent}% benchmark drop applies to the stock part only; the macro part is not in it. This is arithmetic, not a forecast."));
    } else {
        notes.push(
            "Benchmark-drop impact on positions with a beta is arithmetic, not a forecast.".into(),
        );
    }
    Ok(Risk {
        portfolios: book.portfolio_ids,
        benchmark,
        currency: book.currency,
        cash: book.cash,
        capital,
        beta,
        beta_monthly,
        coverage_percent: coverage(unknown),
        monthly_coverage_percent: coverage(unknown_monthly),
        unknown_weight_percent: weight(unknown),
        drop_percent,
        drop_value: beta.map(|_| -known * drop_percent / 100.0),
        holdings,
        macro_holdings,
        excluded_macro_weight_percent: (macro_gross > 0.0).then(|| weight(macro_net)),
        exposure: exposure
            .into_iter()
            .map(|(symbol, value)| Exposure {
                symbol,
                value,
                weight_percent: weight(value),
            })
            .collect(),
        fx: market.fx_rates(),
        notes,
        to_confirm,
        warnings: market.warnings,
        warnings_ko: market.warnings_ko,
        benchmark_reason,
        notices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blend_uses_slope_standard_error_and_the_twenty_return_cutoff() {
        let fit = Fit {
            slope: 2.0,
            se: 0.35,
            n: 20,
        };
        let (value, method) = estimate(Some(fit), Some((1.0, "SECTOR")));
        assert_eq!(value, Some(1.5));
        assert!(method.contains("blended"));
        let (value, method) = estimate(Some(Fit { n: 19, ..fit }), Some((1.0, "SECTOR")));
        assert_eq!(value, Some(1.0));
        assert_eq!(method, "estimate: proxy SECTOR");
        assert_eq!(estimate(Some(fit), None).0, Some(2.0));
        assert_eq!(estimate(None, None).0, None);
    }
}
