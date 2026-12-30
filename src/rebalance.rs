//! Convert percent targets into hypothetical share trades, without writing.
use crate::{
    Assumptions, Result, Session,
    market::{self, FxRate, Market, MarketText},
};
use chrono::Utc;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetBasis {
    #[default]
    ValueWeight,
    Exposure,
}

#[derive(Serialize)]
pub struct Rebalance {
    pub basis: TargetBasis,
    pub portfolio: String,
    pub currency: String,
    pub capital: f64,
    pub cash: f64,
    pub cash_left: f64,
    pub overdraft: bool,
    pub targets: Vec<TargetResult>,
    pub fx: Vec<FxRate>,
    pub notes: Vec<String>,
    #[serde(skip_serializing)]
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub warnings_ko: Vec<String>,
    #[serde(skip)]
    pub notices: Vec<MarketText>,
}

#[derive(Serialize)]
pub struct TargetResult {
    pub symbol: String,
    pub now_percent: f64,
    pub target_percent: f64,
    pub after_percent: f64,
    pub trades: Vec<TradeSize>,
}

#[derive(Serialize)]
pub struct TradeSize {
    pub symbol: String,
    pub side: &'static str,
    pub shares: f64,
    pub price: f64,
    pub quote_at: String,
    pub market_state: &'static str,
    pub money: f64,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub as_you_said: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiple: Option<f64>,
}

fn targets(input: &[String]) -> Result<BTreeMap<String, f64>> {
    if input.is_empty() {
        return Err("give at least one --target SYMBOL=PERCENT".into());
    }
    let mut targets = BTreeMap::new();
    for row in input {
        let (symbol, percent) = row
            .split_once('=')
            .ok_or("use --target SYMBOL=PERCENT, for example --target FERN=20")?;
        let symbol = market::symbol(symbol)?;
        let percent: f64 = percent.trim().trim_end_matches('%').parse()?;
        if !percent.is_finite() || targets.insert(symbol.clone(), percent).is_some() {
            return Err(format!("specify one finite target for {symbol}").into());
        }
    }
    Ok(targets)
}

struct Position {
    symbol: String,
    underlying: String,
    shares: f64,
    price: f64,
    factor: f64,
    multiple: Option<f64>,
    quote: Option<(String, &'static str)>,
    as_you_said: bool,
}

impl Position {
    fn notional(&self) -> f64 {
        self.shares * self.price * self.factor
    }

    fn trade(&self, wanted: f64, fractional: bool) -> Result<(TradeSize, f64)> {
        let (quote_at, market_state) = self.quote.clone().ok_or_else(|| {
            format!(
                "{}: a fresh dated Yahoo quote is needed to size shares",
                self.symbol
            )
        })?;
        let desired = wanted - self.shares;
        if !desired.is_finite() || wanted < -1e-9 && wanted < self.shares {
            return Err(format!(
                "{}: this target requires a short position; name a suitable instrument instead",
                self.symbol
            )
            .into());
        }
        let delta = if fractional {
            desired
        } else {
            let rounded = desired.round();
            if rounded < 0.0 && self.shares >= 0.0 {
                rounded.max(-self.shares.floor())
            } else {
                rounded
            }
        };
        let shares = delta.abs();
        Ok((
            TradeSize {
                symbol: self.symbol.clone(),
                side: if delta > 0.0 {
                    "buy"
                } else if delta < 0.0 {
                    "sell"
                } else {
                    "hold"
                },
                shares,
                price: self.price,
                quote_at,
                market_state,
                money: shares * self.price,
                as_you_said: self.as_you_said,
                multiple: self.multiple,
            },
            delta,
        ))
    }
}

pub(crate) fn run(
    session: &mut Session,
    portfolio: &str,
    raw_targets: &[String],
    capital: Option<f64>,
    fractional: bool,
    basis: TargetBasis,
    assumptions: &Assumptions,
) -> Result<Rebalance> {
    let (config, assumptions) = session.config.with_assumptions(assumptions)?;
    let config = &config;
    let targets = targets(raw_targets)?;
    let p = market::portfolios(session, &[portfolio.to_owned()], false)?.remove(0);
    let balance = session.balance_from(p, None)?;
    let mut market =
        Market::new(&session.client, Utc::now().date_naive()).with_quote_limit_ms(60_000);
    let book = market::book(&mut market, &[balance])?;
    let capital = book.denominator(capital)?;
    let mut notes = vec![
        "Calculation only: nothing was written to Yahoo and no broker order was placed.".into(),
    ];
    let mut notices = Vec::new();
    let exposure = basis == TargetBasis::Exposure;
    let mut positions = Vec::new();
    for (ticker, h) in &book.holdings {
        let chain = market.chain(config, ticker, exposure)?;
        if exposure && let Some(note) = &chain[0].1.note {
            notes.push(note.en.clone());
            notices.push(note.clone());
        }
        positions.push(Position {
            symbol: ticker.clone(),
            underlying: chain.last().unwrap().0.clone(),
            shares: h.shares,
            price: h.price,
            quote: market.quote_stamp(ticker),
            as_you_said: assumptions.contains_key(ticker),
            multiple: chain[0].1.multiple.filter(|_| exposure),
            factor: if exposure {
                chain.iter().map(|(_, model)| model.factor).product()
            } else {
                1.0
            },
        });
    }
    let mut traded = BTreeSet::new();
    let mut cash_left = book.cash;
    let mut lines = Vec::with_capacity(targets.len());
    for (ticker, target_percent) in targets {
        let exact = positions.iter().find(|p| p.symbol == ticker);
        // A fund ticker still means the specific fund. Only an underlying in exposure mode
        // can resolve to a different held ticker, and only when there is a single choice.
        let matches: Vec<_> = if exposure && !exact.is_some_and(|p| p.underlying != p.symbol) {
            positions
                .iter()
                .filter(|p| p.underlying == ticker)
                .collect()
        } else {
            exact.into_iter().collect()
        };
        if matches.len() > 1 {
            let held = matches
                .iter()
                .map(|p| p.symbol.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(format!("{ticker} is held through {held}. Choose which holding to trade; name its fund ticker for an exposure target, or its exact ticker with value weight.").into());
        }
        let new;
        let chosen = if let Some(held) = matches.first() {
            *held
        } else {
            let price = market
                .price(&ticker, &book.currency)?
                .ok_or_else(|| format!("{ticker} has no Yahoo quote"))?;
            if market.get(&ticker).and_then(|c| c.instrument.as_deref()) == Some("INDEX") {
                return Err(format!(
                    "{ticker} is an index. Specify the exact ticker of the instrument to trade."
                )
                .into());
            }
            let chain = market.chain(config, &ticker, exposure)?;
            if exposure && let Some(note) = &chain[0].1.note {
                notes.push(note.en.clone());
                notices.push(note.clone());
            }
            new = Position {
                symbol: ticker.clone(),
                underlying: chain.last().unwrap().0.clone(),
                shares: 0.0,
                price,
                quote: market.quote_stamp(&ticker),
                as_you_said: assumptions.contains_key(&ticker),
                multiple: chain[0].1.multiple.filter(|_| exposure),
                factor: if exposure {
                    chain.iter().map(|(_, model)| model.factor).product()
                } else {
                    1.0
                },
            };
            &new
        };
        if !traded.insert(chosen.symbol.clone()) {
            return Err(format!(
                "{} is in more than one target; choose either its underlying or its ticker.",
                chosen.symbol
            )
            .into());
        }
        if let Some(item) = assumptions.get(&chosen.symbol) {
            let chain = market.chain(config, &chosen.symbol, exposure)?;
            if let Some(note) = market.assumption_note(&chosen.symbol, &chain[0].1, item)? {
                notes.push(note.en.clone());
                notices.push(note);
            }
        }
        let wanted = capital * (target_percent / 100.0);
        let now = chosen.notional();
        let wanted_shares = wanted / (chosen.price * chosen.factor);
        let (trade, delta) = chosen.trade(wanted_shares, fractional)?;
        cash_left -= delta * chosen.price;
        let after = now + delta * chosen.price * chosen.factor;
        lines.push(TargetResult {
            symbol: ticker,
            now_percent: 100.0 * now / capital,
            target_percent,
            after_percent: 100.0 * after / capital,
            trades: vec![trade],
        });
    }
    if cash_left.abs() < 1e-9 {
        cash_left = 0.0;
    }
    let overdraft = cash_left < 0.0;
    if overdraft {
        market.warn(
            "These trades would leave cash below zero.".into(),
            "이대로 거래하면 현금 잔액이 마이너스가 됩니다.".into(),
        );
    }
    Ok(Rebalance {
        basis,
        portfolio: book.portfolio_ids[0].clone(),
        currency: book.currency,
        capital,
        cash: book.cash,
        cash_left,
        overdraft,
        targets: lines,
        fx: market.fx_rates(),
        notes,
        warnings: market.warnings,
        warnings_ko: market.warnings_ko,
        notices,
    })
}
