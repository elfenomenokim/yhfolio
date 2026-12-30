//! Daily Yahoo charts, listing-local returns, and synchronized return regressions.
use crate::{Config, Portfolio, Result, Session, client::Client};
use chrono::{DateTime, Datelike, Months, NaiveDate, SecondsFormat, Utc};
use rmcp::schemars;
use rust_decimal::prelude::ToPrimitive;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) fn symbol(text: &str) -> Result<String> {
    let symbol = text.trim().to_ascii_uppercase();
    if symbol.is_empty()
        || symbol.len() > 48
        || !symbol
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".^=-_".contains(&b))
        || !symbol.bytes().any(|b| b.is_ascii_alphanumeric())
    {
        return Err(format!("{text:?} is not a Yahoo symbol").into());
    }
    Ok(symbol)
}

pub(crate) struct Chart {
    pub name: Option<String>,
    pub instrument: Option<String>,
    pub sector: Option<String>,
    pub category: Option<String>,
    pub currency: Option<String>,
    pub market: Option<String>,
    pub korea: bool,
    pub quote: Option<(f64, i64)>,
    pub market_state: &'static str,
    pub adjusted: BTreeMap<NaiveDate, f64>,
}

fn positive(value: &Value) -> Option<f64> {
    value.as_f64().filter(|n| n.is_finite() && *n > 0.0)
}

impl Chart {
    fn parse(doc: &Value) -> Option<Self> {
        let result = &doc["chart"]["result"][0];
        let meta = result["meta"].as_object()?;
        let text = |key| meta.get(key)?.as_str().map(str::to_owned);
        let zone = text("exchangeTimezoneName");
        let timezone = zone
            .as_deref()
            .and_then(|s| s.parse::<chrono_tz::Tz>().ok());
        let offset = meta.get("gmtoffset").and_then(Value::as_i64).unwrap_or(0);
        let date = |ts| {
            let utc = DateTime::from_timestamp(ts, 0)?;
            timezone
                .map(|tz| utc.with_timezone(&tz).date_naive())
                .or_else(|| {
                    DateTime::from_timestamp(ts.checked_add(offset)?, 0).map(|ts| ts.date_naive())
                })
        };
        let timestamps = result["timestamp"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let adj = &result["indicators"]["adjclose"][0]["adjclose"];
        let close = &result["indicators"]["quote"][0]["close"];
        let adjusted = timestamps
            .iter()
            .enumerate()
            .filter_map(|(i, ts)| Some((date(ts.as_i64()?)?, positive(&adj[i])?)))
            .collect();
        let quote = (|| {
            Some((
                positive(meta.get("regularMarketPrice")?)?,
                meta.get("regularMarketTime")?.as_i64()?,
            ))
        })()
        .or_else(|| {
            timestamps
                .iter()
                .enumerate()
                .rev()
                .find_map(|(i, ts)| Some((positive(&close[i])?, ts.as_i64()?)))
        });
        let market_state = match meta.get("marketState").and_then(Value::as_str) {
            Some("PRE") => "PRE",
            Some("REGULAR") => "REGULAR",
            Some("POST") => "POST",
            Some("CLOSED" | "PREPRE" | "POSTPOST") => "CLOSED",
            _ => {
                let now = Utc::now().timestamp();
                let periods = &result["meta"]["currentTradingPeriod"];
                [("pre", "PRE"), ("regular", "REGULAR"), ("post", "POST")]
                    .into_iter()
                    .find_map(|(key, state)| {
                        let range = &periods[key];
                        (range["start"].as_i64()? <= now && now < range["end"].as_i64()?)
                            .then_some(state)
                    })
                    .unwrap_or(if periods["regular"]["start"].is_number() {
                        "CLOSED"
                    } else {
                        "UNKNOWN"
                    })
            }
        };
        let exchange = text("exchangeName");
        let korea = zone.as_deref() == Some("Asia/Seoul")
            || matches!(exchange.as_deref(), Some("KSC" | "KOE"));
        // Exchanges on the same national trading calendar (e.g. NYSE and Nasdaq) share a market.
        let market = text("exchangeTimezoneName").or(exchange);
        Some(Self {
            name: text("longName").or_else(|| text("shortName")),
            instrument: text("instrumentType"),
            sector: text("sector"),
            category: text("category").or_else(|| text("fundCategory")),
            currency: text("currency"),
            market,
            korea,
            quote,
            market_state,
            adjusted,
        })
    }
}

pub(crate) struct Market<'a> {
    client: &'a Client,
    pub end: NaiveDate,
    charts: BTreeMap<String, Chart>,
    quotes: BTreeMap<String, Option<Chart>>,
    quote_age_ms: u64,
    histories: BTreeSet<String>,
    models: BTreeMap<(String, bool), Instrument>,
    lookup: BTreeMap<String, Value>,
    kinds: BTreeMap<String, AssetKind>,
    uncertain_kind: BTreeSet<String>,
    fx: BTreeMap<(String, String), FxRate>,
    pub warnings: Vec<String>,
    pub warnings_ko: Vec<String>,
}

impl<'a> Market<'a> {
    pub fn new(client: &'a Client, end: NaiveDate) -> Self {
        Self {
            client,
            end,
            charts: BTreeMap::new(),
            quotes: BTreeMap::new(),
            quote_age_ms: 15 * 60_000,
            histories: BTreeSet::new(),
            models: BTreeMap::new(),
            lookup: BTreeMap::new(),
            kinds: BTreeMap::new(),
            uncertain_kind: BTreeSet::new(),
            fx: BTreeMap::new(),
            warnings: Vec::new(),
            warnings_ko: Vec::new(),
        }
    }

    pub fn with_quote_limit_ms(mut self, limit: u64) -> Self {
        self.quote_age_ms = limit;
        self
    }

    pub fn load(&mut self, symbol: &str) -> Result<()> {
        self.load_many(std::iter::once(symbol.to_owned()), true)
    }

    fn quote(&mut self, symbol: &str) -> Result<()> {
        self.load_many(std::iter::once(symbol.to_owned()), false)
    }

    pub fn load_many(
        &mut self,
        symbols: impl IntoIterator<Item = String>,
        history: bool,
    ) -> Result<()> {
        let needed = symbols
            .into_iter()
            .filter(|symbol| {
                if history {
                    !self.histories.contains(symbol)
                } else {
                    symbol != "USD=X" && !self.quotes.contains_key(symbol)
                }
            })
            .collect();
        let results = self.client.public_batch(needed, |symbol| {
            if history {
                self.client.history_chart(symbol)
            } else {
                self.client.market_quote(symbol, self.quote_age_ms)
            }
        })?;
        for (symbol, result) in results {
            if !history {
                let quote = match result {
                    Ok(doc) => Chart::parse(&doc),
                    Err(error) => {
                        self.warn(
                            format!("{symbol}: {error}"),
                            format!("{symbol}: 야후 시세를 받지 못했습니다."),
                        );
                        None
                    }
                };
                self.quotes.insert(symbol, quote);
                continue;
            }
            self.histories.insert(symbol.clone());
            match result {
                Ok(doc) => {
                    if let Some(chart) = Chart::parse(&doc) {
                        self.charts.insert(symbol, chart);
                    } else if history && !self.charts.contains_key(&symbol) {
                        self.warn(
                            format!("{symbol}: no Yahoo price history"),
                            format!("{symbol}: 야후에 가격 이력이 없습니다."),
                        );
                    }
                }
                Err(error) => self.warn(
                    format!("{symbol}: {error}"),
                    format!("{symbol}: 야후에서 가격 이력을 받지 못했습니다."),
                ),
            }
        }
        Ok(())
    }

    pub fn warn(&mut self, en: String, ko: String) {
        self.warnings.push(en);
        self.warnings_ko.push(ko);
    }

    pub fn get(&self, symbol: &str) -> Option<&Chart> {
        self.charts.get(symbol).or_else(|| self.quote_chart(symbol))
    }

    fn quote_chart(&self, symbol: &str) -> Option<&Chart> {
        self.quotes.get(symbol)?.as_ref()
    }

    pub fn quote_stamp(&self, symbol: &str) -> Option<(String, &'static str)> {
        let chart = self.quote_chart(symbol)?;
        let (_, time) = chart.quote?;
        Some((
            DateTime::from_timestamp(time, 0)?.to_rfc3339_opts(SecondsFormat::Secs, true),
            chart.market_state,
        ))
    }

    pub fn fit(
        &self,
        symbol: &str,
        benchmark: &str,
        months: u32,
        interval: Interval,
    ) -> Option<Fit> {
        fit(
            &self.get(symbol)?.adjusted,
            &self.get(benchmark)?.adjusted,
            self.end - Months::new(months),
            self.end,
            interval,
            match interval {
                Interval::Month => months.try_into().ok(),
                _ => None,
            },
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq, schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum AssetKind {
    Stock,
    Macro,
}

impl std::str::FromStr for AssetKind {
    type Err = &'static str;
    fn from_str(text: &str) -> std::result::Result<Self, Self::Err> {
        match text {
            "stock" => Ok(Self::Stock),
            "macro" => Ok(Self::Macro),
            _ => Err("kind must be stock or macro"),
        }
    }
}

impl AssetKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::Macro => "macro",
        }
    }
}

/// A message for the terminal, separate from the report's wire format.
#[derive(Clone, Debug)]
pub struct MarketText {
    pub en: String,
    pub ko: String,
}

impl MarketText {
    pub(crate) fn new(en: impl Into<String>, ko: impl Into<String>) -> Self {
        Self {
            en: en.into(),
            ko: ko.into(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Instrument {
    pub underlying: String,
    pub multiple: Option<f64>,
    pub factor: f64,
    pub note: Option<MarketText>,
}

#[derive(Clone, Debug, Serialize)]
pub struct FxRate {
    pub from: String,
    pub to: String,
    pub rate: f64,
    pub yahoo_symbol: String,
    pub at: String,
}

#[derive(Debug)]
pub(crate) struct Holding {
    pub shares: f64,
    pub price: f64,
    pub value: f64,
    pub korea: bool,
}

pub(crate) struct Book {
    pub currency: String,
    pub cash: f64,
    pub holdings: BTreeMap<String, Holding>,
    pub portfolio_ids: Vec<String>,
}

impl Book {
    pub fn denominator(&self, capital: Option<f64>) -> Result<f64> {
        let value = capital
            .unwrap_or_else(|| self.cash + self.holdings.values().map(|h| h.value).sum::<f64>());
        if !value.is_finite() || value <= 0.0 {
            return Err("net value must be positive; give --capital with a positive amount".into());
        }
        Ok(value)
    }
}

fn units(currency: &str) -> (&str, f64) {
    match currency {
        "GBp" | "GBX" => ("GBP", 0.01),
        "ZAc" => ("ZAR", 0.01),
        "ILA" => ("ILS", 0.01),
        _ => (currency, 1.0),
    }
}

impl Market<'_> {
    pub fn fx_rates(&self) -> Vec<FxRate> {
        self.fx.values().cloned().collect()
    }

    fn rate(&mut self, from: &str, to: &str) -> Result<f64> {
        let (from, scale) = units(from);
        let (to, target_scale) = units(to);
        if from == to {
            return Ok(scale / target_scale);
        }
        if [from, to]
            .into_iter()
            .any(|c| c.len() != 3 || !c.bytes().all(|b| b.is_ascii_uppercase()))
        {
            return Err(format!("cannot convert {from} to {to}: unknown currency").into());
        }
        let pair = (from.to_owned(), to.to_owned());
        if let Some(rate) = self.fx.get(&pair) {
            return Ok(rate.rate * scale / target_scale);
        }
        let mut quote: Option<FxRate> = None;
        // Yahoo rounds a small rate to four decimals: 0.0008 for a won worth 0.00075 dollars.
        // The opposite pair (1331.97) keeps its digits, so it wins when the direct one is below 1.
        for (symbol, invert) in [
            (crate::returns::rate_symbol(from, to), false),
            (crate::returns::rate_symbol(to, from), true),
        ] {
            self.quote(&symbol)?;
            if let Some((price, ts)) = self.quote_chart(&symbol).and_then(|c| c.quote)
                && let Some(at) = DateTime::from_timestamp(ts, 0)
            {
                quote = Some(FxRate {
                    from: from.into(),
                    to: to.into(),
                    rate: if invert { 1.0 / price } else { price },
                    yahoo_symbol: symbol,
                    at: at.to_rfc3339_opts(SecondsFormat::Secs, true),
                });
                if invert || price >= 1.0 {
                    break;
                }
            }
        }
        let quote = quote
            .ok_or_else(|| format!("Yahoo did not return a dated exchange rate for {from}/{to}"))?;
        let rate = quote.rate;
        self.fx.insert(pair, quote);
        Ok(rate * scale / target_scale)
    }

    pub fn price(&mut self, symbol: &str, currency: &str) -> Result<Option<f64>> {
        // USD=X on a portfolio is a USD holding, a unit of the currency itself.
        // It needs a conversion quote only when the report uses a different unit.
        if symbol == "USD=X" {
            return self.rate("USD", currency).map(Some);
        }
        self.quote(symbol)?;
        let Some((price, from)) = self
            .quote_chart(symbol)
            .and_then(|c| Some((c.quote?.0, c.currency.clone()?)))
        else {
            return Ok(None);
        };
        Ok(Some(price * self.rate(&from, currency)?))
    }

    fn lookup(&mut self, symbol: &str) -> Result<&Value> {
        if !self.lookup.contains_key(symbol) {
            let row = match self.client.market_lookup(symbol) {
                Ok(row) => row,
                Err(error) if error.ends_the_session() => return Err(error),
                Err(error) => {
                    self.warn(
                        format!("{symbol}: classification details unavailable ({error})"),
                        format!("{symbol}: 야후에서 종목 분류 정보를 받지 못했습니다."),
                    );
                    Value::Null
                }
            };
            self.lookup.insert(symbol.to_owned(), row);
        }
        Ok(&self.lookup[symbol])
    }

    pub fn sector(&mut self, symbol: &str) -> Result<Option<String>> {
        if let Some(sector) = self.get(symbol).and_then(|c| c.sector.clone()) {
            return Ok(Some(sector));
        }
        let row = self.lookup(symbol)?;
        Ok(row["sector"]
            .as_str()
            .or_else(|| row["sectorDisp"].as_str())
            .map(str::to_owned))
    }

    fn known_kind(config: &Config, ticker: &str) -> Option<AssetKind> {
        let settings = config.symbols.get(ticker);
        settings
            .and_then(|s| s.kind)
            .or_else(|| settings.and_then(|s| config.symbols.get(s.underlying.as_deref()?)?.kind))
            .or_else(|| ticker.ends_with("=X").then_some(AssetKind::Macro))
            .or_else(|| {
                funds()
                    .find(|(s, _, _, _)| *s == ticker)
                    .map(|(_, _, _, kind)| kind)
            })
    }

    fn metadata_kind(&self, ticker: &str) -> Option<AssetKind> {
        let chart = self.get(ticker);
        let row = self.lookup.get(ticker);
        let kind = type_kind(
            chart.and_then(|c| c.instrument.as_deref()),
            chart.and_then(|c| c.category.as_deref()),
        );
        kind.or_else(|| {
            let row = row?;
            type_kind(
                row["quoteType"].as_str(),
                row["category"]
                    .as_str()
                    .or_else(|| row["fundCategory"].as_str()),
            )
        })
        .or_else(|| chart.and_then(|c| c.name.as_deref()).and_then(name_kind))
        .or_else(|| {
            let row = row?;
            row["longname"]
                .as_str()
                .or_else(|| row["shortname"].as_str())
                .and_then(name_kind)
        })
    }

    pub fn classify(&mut self, config: &Config, symbols: &BTreeSet<String>) -> Result<()> {
        let candidates: BTreeSet<_> = symbols
            .iter()
            .cloned()
            .chain(
                symbols
                    .iter()
                    .filter_map(|ticker| config.symbols.get(ticker)?.underlying.clone()),
            )
            .collect();
        let need = candidates
            .iter()
            .filter(|ticker| Self::known_kind(config, ticker).is_none())
            .cloned()
            .collect();
        for (ticker, result) in self
            .client
            .public_batch(need, |ticker| self.client.market_lookup(ticker))?
        {
            if let Ok(row) = result {
                self.lookup.insert(ticker, row);
            }
        }
        // An unclassified fund can have a category in its quote metadata even if search did not
        // provide it. This fallback still does not request a long chart for a non-stock position.
        let need = candidates
            .iter()
            .filter(|ticker| {
                Self::known_kind(config, ticker).is_none() && self.metadata_kind(ticker).is_none()
            })
            .cloned()
            .collect::<Vec<_>>();
        self.load_many(need, false)?;
        for ticker in symbols {
            let settings = config.symbols.get(ticker);
            let kind = settings
                .and_then(|s| s.kind)
                .or_else(|| {
                    let underlying = settings?.underlying.as_deref()?;
                    Self::known_kind(config, underlying).or_else(|| self.metadata_kind(underlying))
                })
                .or_else(|| Self::known_kind(config, ticker))
                .or_else(|| self.metadata_kind(ticker))
                .or_else(|| {
                    let name = self.name(ticker)?;
                    let korea = ticker.ends_with(".KS") || ticker.ends_with(".KQ");
                    (self.is_fund(ticker) && fund_hint(name, korea).is_some())
                        .then_some(AssetKind::Stock)
                })
                .unwrap_or_else(|| {
                    self.uncertain_kind.insert(ticker.clone());
                    if !settings.is_some_and(crate::SymbolSettings::has_details) {
                        self.warn(format!("{ticker}: investment type not available from Yahoo; treated as stock."),
                            format!("{ticker}: 야후에서 상품 유형을 확인할 수 없어 주식으로 계산했습니다."));
                    }
                    AssetKind::Stock
                });
            self.kinds.insert(ticker.clone(), kind);
        }
        Ok(())
    }

    pub fn kind(&self, ticker: &str) -> AssetKind {
        self.kinds[ticker]
    }

    pub fn kind_uncertain(&self, ticker: &str) -> bool {
        self.uncertain_kind.contains(ticker)
    }

    pub fn name(&self, ticker: &str) -> Option<&str> {
        self.get(ticker)
            .and_then(|c| c.name.as_deref())
            .or_else(|| {
                let hit = self.lookup.get(ticker)?;
                hit["longname"]
                    .as_str()
                    .or_else(|| hit["shortname"].as_str())
            })
    }

    pub fn is_fund(&self, ticker: &str) -> bool {
        match self
            .get(ticker)
            .and_then(|c| c.instrument.as_deref())
            .or_else(|| self.quote_chart(ticker)?.instrument.as_deref())
            .or_else(|| self.lookup.get(ticker)?["quoteType"].as_str())
        {
            Some("ETF" | "ETN" | "MUTUALFUND") => true,
            Some("EQUITY" | "ADR" | "INDEX") => false,
            _ => self.name(ticker).is_some_and(|name| {
                name.split(|c: char| !c.is_alphanumeric()).any(|word| {
                    word.eq_ignore_ascii_case("ETF") || word.eq_ignore_ascii_case("ETN")
                })
            }),
        }
    }

    /// Check a supplied reference against observed returns, without using the check to override it.
    pub fn assumption_note(
        &mut self,
        ticker: &str,
        model: &Instrument,
        item: &crate::FundAssumption,
    ) -> Result<Option<MarketText>> {
        if ticker == model.underlying || item.underlying.is_none() && item.multiple.is_none() {
            return Ok(None);
        }
        self.load_many([ticker.to_owned(), model.underlying.clone()], true)?;
        let Some(fit) = self
            .fit(ticker, &model.underlying, 24, Interval::Week)
            .filter(|f| f.n >= 20)
        else {
            return Ok(None);
        };
        let reference = &model.underlying;
        let (en, ko) = if model.factor.is_sign_positive() != fit.slope.is_sign_positive()
            && fit.slope.abs() > (2.0 * fit.se).max(0.15)
        {
            if model.factor > 0.0 {
                (
                    format!("moves against {reference}, not with it"),
                    format!("실제 수익률은 {reference}와 반대 방향으로 움직였습니다."),
                )
            } else {
                (
                    format!("moves with {reference}, not against it"),
                    format!("실제 수익률은 {reference}와 같은 방향으로 움직였습니다."),
                )
            }
        } else if item.multiple.is_some()
            && (fit.slope - model.factor).abs() > (2.0 * fit.se).max(0.35 * model.factor.abs())
        {
            (
                format!(
                    "observed weekly slope vs {reference} is {:.2}, not {:.2}",
                    fit.slope, model.factor
                ),
                format!(
                    "{reference} 대비 실제 주간 등락률은 {}배가 아니라 약 {:.2}배였습니다.",
                    model.factor, fit.slope
                ),
            )
        } else {
            return Ok(None);
        };
        Ok(Some(MarketText::new(
            format!("{ticker}: {en}; kept the assumption as you said."),
            format!("{ticker}: {ko} 계산에는 말씀하신 값을 썼습니다."),
        )))
    }

    pub fn chain(
        &mut self,
        config: &Config,
        ticker: &str,
        verify: bool,
    ) -> Result<Vec<(String, Instrument)>> {
        let mut symbol = ticker.to_owned();
        let mut chain = Vec::new();
        loop {
            if chain.iter().any(|(ticker, _)| ticker == &symbol) {
                return Err(format!("cyclic underlying settings for {ticker}").into());
            }
            let model = self.model(config, &symbol, verify)?;
            let terminal = model.underlying == symbol;
            let next = model.underlying.clone();
            chain.push((symbol, model));
            if terminal {
                return Ok(chain);
            }
            symbol = next;
        }
    }

    fn model(&mut self, config: &Config, symbol: &str, verify: bool) -> Result<Instrument> {
        let key = (symbol.to_owned(), verify);
        if let Some(model) = self.models.get(&key) {
            return Ok(model.clone());
        }
        let model = self.resolve_model(config, symbol, verify)?;
        self.models.insert(key, model.clone());
        Ok(model)
    }

    fn resolve_model(&mut self, config: &Config, symbol: &str, verify: bool) -> Result<Instrument> {
        if verify {
            self.quote(symbol)?;
        }
        let settings = config.symbols.get(symbol);
        let listed = funds().find(|(ticker, _, _, _)| *ticker == symbol);
        let name = self.is_fund(symbol).then(|| self.name(symbol)).flatten();
        let proposed = name.and_then(name_multiple);
        let assigned = settings
            .and_then(|s| s.multiple)
            .or(listed.map(|(_, m, _, _)| m));
        let specified_reference = settings.and_then(|s| s.underlying.as_deref());
        let Some(multiple) = assigned
            .or(proposed)
            .or_else(|| specified_reference.map(|_| 1.0))
        else {
            return Ok(Instrument {
                underlying: symbol.into(),
                multiple: None,
                factor: 1.0,
                note: None,
            });
        };
        let named = (multiple != 1.0)
            .then(|| name.and_then(name_underlying))
            .flatten();
        let underlying = settings
            .and_then(|s| s.underlying.clone())
            .or_else(|| listed.map(|(_, _, u, _)| u.to_owned()))
            .or(named)
            .filter(|u| u != symbol);
        if let Some(underlying) = underlying {
            let trusted = listed.is_some()
                || specified_reference.is_some() && (assigned.is_some() || multiple == 1.0);
            let fit = if !trusted && verify {
                self.load_many([symbol.to_owned(), underlying.clone()], true)?;
                self.fit(symbol, &underlying, 12, Interval::Day)
            } else {
                None
            };
            if trusted || fit.is_some_and(|f| tracks(f, multiple)) {
                return Ok(Instrument {
                    underlying,
                    multiple: (multiple != 1.0).then_some(multiple),
                    factor: multiple,
                    note: None,
                });
            }
            if specified_reference.is_some() {
                return Ok(Instrument {
                    note: verify.then(|| MarketText::new(
                        format!("{symbol}: the name's multiple was not confirmed; used the supplied reference {underlying} without scaling."),
                        format!("{symbol}: 이름에 나온 배율은 확인하지 못해, 지정한 {underlying}에 배율을 적용하지 않았습니다."),
                    )),
                    underlying,
                    multiple: None,
                    factor: 1.0,
                });
            }
        }
        if multiple == 1.0 {
            return Ok(Instrument {
                underlying: symbol.into(),
                multiple: None,
                factor: 1.0,
                note: None,
            });
        }
        let explicit_multiple = settings.and_then(|s| s.multiple).is_some();
        let (en, ko) = if explicit_multiple {
            (
                "underlying not confirmed; shown under its own symbol with the configured multiple.",
                "기초자산을 확인하지 못해 이 종목에 지정한 배율을 적용했습니다.",
            )
        } else {
            (
                "underlying or multiple not confirmed; shown on its own, without scaling.",
                "기초자산이나 배율을 확인하지 못해 배율을 적용하지 않았습니다.",
            )
        };
        Ok(Instrument {
            underlying: symbol.into(),
            multiple: Some(multiple),
            factor: if explicit_multiple { multiple } else { 1.0 },
            note: Some(MarketText::new(
                format!("{symbol}: {en}"),
                format!("{symbol}: {ko}"),
            )),
        })
    }
}

pub(crate) fn funds() -> impl Iterator<Item = (&'static str, f64, &'static str, AssetKind)> {
    include_str!("../data/funds.csv")
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut cols = line.split(',');
            let (ticker, multiple, underlying) =
                (cols.next()?, cols.next()?.parse().ok()?, cols.next()?);
            let kind = match cols.next()? {
                "stock" => AssetKind::Stock,
                "macro" => AssetKind::Macro,
                _ => return None,
            };
            Some((ticker, multiple, underlying, kind))
        })
}

fn type_kind(instrument: Option<&str>, category: Option<&str>) -> Option<AssetKind> {
    match instrument {
        Some("EQUITY" | "ADR") => Some(AssetKind::Stock),
        Some("CURRENCY" | "CRYPTOCURRENCY" | "FUTURE" | "BOND" | "MONEYMARKET") => {
            Some(AssetKind::Macro)
        }
        _ => category.and_then(name_kind),
    }
}

fn name_kind(name: &str) -> Option<AssetKind> {
    let upper = name.to_uppercase();
    let words: Vec<_> = upper
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let matches = |phrases: &[&str]| {
        phrases.iter().any(|phrase| {
            let phrase: Vec<_> = phrase.split_whitespace().collect();
            words.windows(phrase.len()).any(|group| group == phrase)
        })
    };
    // Names are only a fallback. Identify stock sectors before commodity names, and never
    // mistake words in country/company names, currency hedging or low-volatility styles for
    // holdings of the currency, commodity or VIX itself.
    if matches(&[
        "MINERS",
        "MINING",
        "PRODUCERS",
        "EQUITY",
        "EQUITIES",
        "STOCK",
        "STOCKS",
        "CRYPTO INDUSTRY",
        "OIL AND GAS EXPLORATION",
    ]) {
        return Some(AssetKind::Stock);
    }
    if matches(&[
        "VIX",
        "VOLATILITY FUTURES",
        "VOLATILITY INDEX FUTURES",
        "BOND",
        "BONDS",
        "TREASURY",
        "TREASURIES",
        "MONEY MARKET",
        "CASH MANAGEMENT",
        "FIXED INCOME",
        "BANK LOAN",
        "MUNICIPAL",
        "TIPS",
        "BILL ETF",
        "COMMODITY",
        "COMMODITIES",
        "NATURAL GAS FUND",
        "NATURAL GAS FUTURES",
        "CRUDE OIL",
        "OIL FUND",
        "GOLD",
        "SILVER",
        "PLATINUM",
        "PALLADIUM",
        "DOLLAR INDEX",
        "DOLLAR FUTURES",
        "CURRENCY FUND",
        "BITCOIN",
        "ETHER",
        "ETHEREUM",
        "SOLANA",
        "DOGECOIN",
        "CARDANO",
        "CHAINLINK",
        "DIGITAL ASSET",
        "DIGITAL ASSETS",
        "XRP ETF",
        "채권",
        "국고채",
        "머니마켓",
        "머니마켓액티브",
        "CD금리",
        "CD금리액티브",
        "KOFR",
        "KOFR금리액티브",
        "단기채",
        "단기채권",
        "원유",
        "원자재",
        "달러선물",
        "미국달러선물",
        "골드선물",
        "금현물",
        "금선물",
    ]) {
        return Some(AssetKind::Macro);
    }
    if matches(&[
        "S P 500",
        "NASDAQ 100",
        "RUSSELL",
        "DOW JONES",
        "MSCI",
        "KOSPI",
        "KOSDAQ",
        "LARGE BLEND",
        "LARGE GROWTH",
        "LARGE VALUE",
        "MID CAP",
        "SMALL BLEND",
        "QQQ",
        "코스닥",
        "코스닥150",
        "코스피",
        "코스피200",
    ]) {
        return Some(AssetKind::Stock);
    }
    None
}

pub(crate) fn name_multiple(name: &str) -> Option<f64> {
    let upper = name.to_uppercase();
    // "Short-term bond" and "ultra-short duration" describe maturity, not a short position.
    let maturity = [
        "SHORT-TERM",
        "SHORT TERM",
        "SHORT-DURATION",
        "SHORT DURATION",
        "SHORT-MATURITY",
        "SHORT MATURITY",
        "ULTRA-SHORT",
        "ULTRA SHORT",
    ]
    .iter()
    .any(|phrase| upper.contains(phrase));
    let inverse = ["INVERSE", "ULTRASHORT", "BEAR", "인버스"]
        .iter()
        .any(|word| upper.contains(word))
        || !maturity && upper.split_whitespace().any(|word| word == "SHORT");
    let explicit = upper
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '.' || c == '×'))
        .find_map(|token| {
            token
                .strip_suffix(['X', '×'])
                .and_then(|n| n.parse::<f64>().ok())
                .filter(|m| m.is_finite() && *m != 0.0)
        });
    let multiple = explicit.or_else(|| {
        if upper.contains("ULTRAPRO") {
            Some(3.0)
        } else if upper.contains("ULTRASHORT")
            || !maturity && upper.split_whitespace().any(|w| w == "ULTRA")
            || upper.contains("레버리지")
        {
            Some(2.0)
        } else if inverse {
            Some(1.0)
        } else {
            None
        }
    })?;
    Some(if inverse { -multiple.abs() } else { multiple })
}

/// A candidate for a question, not a mapping or an assertion about the fund's official index.
#[derive(Clone, Copy)]
pub(crate) struct FundHint {
    pub ticker: &'static str,
    pub en: &'static str,
    pub ko: &'static str,
}

pub(crate) fn fund_hint(name: &str, korea: bool) -> Option<FundHint> {
    let upper = name.to_uppercase();
    let words: Vec<_> = upper
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let has = |terms: &[&str]| {
        terms.iter().any(|term| {
            if term.is_ascii() {
                let parts: Vec<_> = term.split_whitespace().collect();
                words.windows(parts.len()).any(|w| w == parts)
            } else {
                upper.contains(term)
            }
        })
    };
    let hint = |ticker, en, ko| Some(FundHint { ticker, en, ko });
    for (terms, ticker, en, ko) in [
        (
            &["S P 500", "S P500", "SP500"][..],
            "SPY",
            "the S&P 500",
            "S&P 500",
        ),
        (
            &["NASDAQ 100", "NASDAQ100", "나스닥100", "나스닥 100"],
            "QQQ",
            "the Nasdaq-100",
            "나스닥100",
        ),
        (
            &["KOSPI 200", "코스피200", "코스피 200"],
            "069500.KS",
            "the KOSPI 200",
            "코스피200",
        ),
        (
            &["KOSDAQ 150", "코스닥150", "코스닥 150"],
            "229200.KS",
            "the KOSDAQ 150",
            "코스닥150",
        ),
        (
            &["GOLD MINERS", "GOLD MINING", "금광"],
            "GDX",
            "gold-mining stocks",
            "금광 기업 주식",
        ),
        (
            &["CHINA", "CHINESE", "CSI 300", "중국", "차이나"],
            "MCHI",
            "Chinese stocks",
            "중국 주식",
        ),
        (
            &["JAPAN", "JAPANESE", "NIKKEI", "일본", "닛케이"],
            "EWJ",
            "Japanese stocks",
            "일본 주식",
        ),
        (
            &["INDIA", "INDIAN", "NIFTY", "인도"],
            "INDA",
            "Indian stocks",
            "인도 주식",
        ),
        (
            &["EUROPE", "EUROPEAN", "유럽"],
            "VGK",
            "European stocks",
            "유럽 주식",
        ),
    ] {
        if has(terms) {
            return hint(ticker, en, ko);
        }
    }
    let us = has(&["US", "U S", "UNITED STATES", "미국", "PHLX", "필라델피아"]);
    let domestic = !us && (korea || has(&["KOREA", "KOREAN", "국내", "한국"]));
    let global = has(&["GLOBAL", "WORLD", "글로벌", "해외"]);
    if has(&["2차전지", "SECONDARY BATTERY", "LITHIUM BATTERY"]) {
        return if domestic && !global {
            hint("305720.KS", "Korean battery stocks", "국내 2차전지 주식")
        } else {
            hint("LIT", "lithium and battery stocks", "리튬·배터리 관련 주식")
        };
    }
    if global {
        return None;
    }
    for (terms, us, kr) in [
        (
            &["SEMICONDUCTOR", "SEMICONDUCTORS", "반도체"][..],
            ("SOXX", "US semiconductor stocks", "미국 반도체 주식"),
            Some((
                "091160.KS",
                "Korean semiconductor stocks",
                "국내 반도체 주식",
            )),
        ),
        (
            &["BIOTECH", "BIOTECHNOLOGY", "바이오"],
            ("XBI", "US biotechnology stocks", "미국 바이오 주식"),
            Some((
                "244580.KS",
                "Korean biotechnology stocks",
                "국내 바이오 주식",
            )),
        ),
        (
            &["DIVIDEND", "DIVIDENDS", "배당"],
            ("SCHD", "US dividend stocks", "미국 배당주"),
            Some(("279530.KS", "Korean dividend stocks", "국내 배당주")),
        ),
        (
            &["TECHNOLOGY", "TECH", "테크", "기술주"],
            ("XLK", "US technology stocks", "미국 기술주"),
            None,
        ),
        (
            &["FINANCIALS", "FINANCIAL SECTOR", "금융"],
            ("XLF", "US financial stocks", "미국 금융주"),
            None,
        ),
        (
            &["ENERGY", "에너지"],
            ("XLE", "US energy stocks", "미국 에너지 주식"),
            None,
        ),
        (
            &[
                "SMALL CAP",
                "SMALL CAPS",
                "RUSSELL 2000",
                "소형주",
                "러셀2000",
            ],
            ("IWM", "US small-cap stocks", "미국 소형주"),
            None,
        ),
    ] {
        if has(terms) {
            return (if domestic { kr } else { Some(us) }).map(|(ticker, en, ko)| FundHint {
                ticker,
                en,
                ko,
            });
        }
    }
    None
}

fn name_underlying(name: &str) -> Option<String> {
    let upper = name.to_uppercase();
    let broad = if upper.contains("NASDAQ-100") || upper.contains("NASDAQ 100") {
        Some("QQQ")
    } else if (upper.contains("S&P 500") || upper.contains("S&P500"))
        && !upper.contains("EQUAL WEIGHT")
    {
        Some("SPY")
    } else if upper.contains("코스닥150") {
        Some("229200.KS")
    } else if upper.contains("코스피200") || upper.contains("KOSPI 200") {
        Some("069500.KS")
    } else {
        None
    };
    if let Some(ticker) = broad {
        return Some(ticker.into());
    }
    // Single-stock fund names often say either "2X Long FERN" or "FERN Bull 2X".
    let words: Vec<_> = name
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-')
        .filter(|w| !w.is_empty())
        .collect();
    let candidate = |word: &&str| {
        (1..=7).contains(&word.len())
            && word.as_bytes()[0].is_ascii_uppercase()
            && *word == word.to_ascii_uppercase()
            && !matches!(
                *word,
                "DAILY"
                    | "TERM"
                    | "TARGET"
                    | "ETF"
                    | "INDEX"
                    | "SHARES"
                    | "STRATEGY"
                    | "USD"
                    | "LONG"
                    | "SHORT"
                    | "BEAR"
                    | "BULL"
            )
    };
    words.iter().enumerate().find_map(|(i, word)| {
        let next = match word.to_ascii_uppercase().as_str() {
            "BULL" | "BEAR" => i
                .checked_sub(1)
                .and_then(|j| words.get(j).copied())
                .filter(candidate)
                .or_else(|| words.get(i + 1).copied().filter(candidate)),
            "LONG" | "SHORT" | "INVERSE" => words.get(i + 1).copied().filter(candidate),
            _ => None,
        }?;
        symbol(next).ok()
    })
}

pub(crate) fn portfolios(
    session: &mut Session,
    ids: &[String],
    all: bool,
) -> Result<Vec<Portfolio>> {
    let available = session.portfolios()?;
    let mut found = Vec::new();
    if ids.is_empty() {
        found.extend(
            available
                .into_iter()
                .filter(|p| !p.is_watchlist() && (all || p.in_total != Some(false))),
        );
    } else {
        let mut seen = BTreeSet::new();
        for selector in ids {
            let mut matching = available
                .iter()
                .filter(|p| p.name.eq_ignore_ascii_case(selector));
            let item = available
                .iter()
                .find(|p| p.id == *selector)
                .or_else(|| {
                    let first = matching.next()?;
                    matching.next().is_none().then_some(first)
                })
                .ok_or_else(|| {
                    format!("No unique portfolio matches {selector:?}; use an ID from yhfolio list")
                })?;
            if item.is_watchlist() {
                return Err(
                    format!("{} is a watchlist, not a portfolio of holdings", item.name).into(),
                );
            }
            if seen.insert(&item.id) {
                found.push(item.clone());
            }
        }
    }
    if found.is_empty() {
        return Err("no investment portfolios selected; see yhfolio list".into());
    }
    Ok(found)
}

pub(crate) fn book(market: &mut Market<'_>, balances: &[crate::Balance]) -> Result<Book> {
    let currency = balances
        .iter()
        .find_map(|b| b.portfolio.currency.clone())
        .unwrap_or_else(|| "USD".into());
    let mut result = Book {
        currency,
        cash: 0.0,
        holdings: BTreeMap::new(),
        portfolio_ids: Vec::new(),
    };
    let symbols = balances
        .iter()
        .flat_map(|b| b.shares.keys().map(|ticker| symbol(ticker)))
        .collect::<Result<BTreeSet<_>>>()?;
    market.load_many(symbols, false)?;
    for b in balances {
        let p = &b.portfolio;
        result.portfolio_ids.push(p.id.clone());
        if let Some(cash) = b.cash.and_then(|d| d.to_f64()) {
            if cash != 0.0 {
                let from = p
                    .cash_currency()
                    .ok_or_else(|| format!("{} has a cash balance but no currency", p.id))?;
                result.cash += cash * market.rate(from, &result.currency)?;
            }
        } else {
            market.warn(
                format!("{}: Yahoo provided no cash balance; treated as zero.", p.id),
                format!("{}: 야후에 현금 잔액이 없어 0으로 계산했습니다.", p.id),
            );
        }
        for (ticker, shares) in &b.shares {
            let shares = shares
                .to_f64()
                .ok_or_else(|| format!("{ticker}: invalid share count"))?;
            let ticker = symbol(ticker)?;
            let price = match market.price(&ticker, &result.currency)? {
                Some(price) => price,
                None => {
                    let value = p.positions.iter().find(|pos| pos.symbol.eq_ignore_ascii_case(&ticker)).and_then(|p| p.worth.market_value).ok_or_else(|| format!("{ticker}: Yahoo returned neither a quote nor a position value; cannot total this portfolio"))?;
                    let from = p
                        .currency
                        .as_deref()
                        .ok_or_else(|| format!("{ticker}: position value has no currency"))?;
                    market.warn(
                        format!(
                            "{ticker}: using the position value from Yahoo, not a chart quote."
                        ),
                        format!("{ticker}: 시세 대신 야후 보유 내역의 평가액을 썼습니다."),
                    );
                    value * market.rate(from, &result.currency)? / shares
                }
            };
            let korea = market.get(&ticker).is_some_and(|c| c.korea)
                || ticker.ends_with(".KS")
                || ticker.ends_with(".KQ");
            let h = result.holdings.entry(ticker).or_insert(Holding {
                shares: 0.0,
                price,
                value: 0.0,
                korea,
            });
            h.shares += shares;
            h.value += shares * price;
            h.price = if h.shares == 0.0 {
                price
            } else {
                h.value / h.shares
            };
        }
    }
    Ok(result)
}

#[derive(Clone, Copy)]
pub(crate) enum Interval {
    Day,
    Week,
    Month,
}

#[derive(Clone, Copy)]
pub(crate) struct Fit {
    pub slope: f64,
    pub se: f64,
    pub n: usize,
}

fn fit(
    asset: &BTreeMap<NaiveDate, f64>,
    benchmark: &BTreeMap<NaiveDate, f64>,
    start: NaiveDate,
    end: NaiveDate,
    interval: Interval,
    limit: Option<usize>,
) -> Option<Fit> {
    let bucket = |day: NaiveDate| match interval {
        Interval::Day => (day.year(), day.ordinal()),
        Interval::Week => (day.iso_week().year(), day.iso_week().week()),
        Interval::Month => (day.year(), day.month()),
    };
    // Select the final *common* close date per bucket, including the last anchor before start.
    let mut prices = BTreeMap::new();
    for (&date, &y) in asset.range((start - Months::new(1))..=end) {
        if let Some(&x) = benchmark.get(&date) {
            prices.insert(bucket(date), (date, x, y));
        }
    }
    let prices: Vec<_> = prices.into_values().collect();
    let pairs: Vec<_> = prices
        .windows(2)
        .filter_map(|p| {
            let (_, x0, y0) = p[0];
            let (day, x, y) = p[1];
            let (dx, dy) = (x / x0 - 1.0, y / y0 - 1.0);
            (day > start && dx.is_finite() && dy.is_finite()).then_some((dx, dy))
        })
        .collect();
    let start = limit.map_or(0, |n| pairs.len().saturating_sub(n));
    regression(&pairs[start..])
}

fn regression(pairs: &[(f64, f64)]) -> Option<Fit> {
    let n = pairs.len();
    if n < 3 {
        return None;
    }
    let count = f64::from(u32::try_from(n).ok()?);
    let mx = pairs.iter().map(|p| p.0).sum::<f64>() / count;
    let my = pairs.iter().map(|p| p.1).sum::<f64>() / count;
    let xx = pairs.iter().map(|p| (p.0 - mx).powi(2)).sum::<f64>();
    if xx <= f64::EPSILON {
        return None;
    }
    let xy = pairs.iter().map(|p| (p.0 - mx) * (p.1 - my)).sum::<f64>();
    let slope = xy / xx;
    let variance = pairs
        .iter()
        .map(|p| (p.1 - my - slope * (p.0 - mx)).powi(2))
        .sum::<f64>()
        / (count - 2.0);
    let se = (variance / xx).sqrt();
    (slope.is_finite() && se.is_finite()).then_some(Fit { slope, se, n })
}

pub(crate) fn tracks(fit: Fit, multiple: f64) -> bool {
    fit.n >= 20 && (fit.slope - multiple).abs() <= 0.15 * multiple.abs()
}

#[cfg(test)]
mod audit {
    use super::*;
    use crate::Paths;

    #[test]
    #[ignore = "sequential public quote acceptance; requires a private scratch state folder"]
    fn public_charts() -> Result<()> {
        let path =
            std::env::var("YHFOLIO_AUDIT_STATE").expect("set a private scratch state folder");
        let client = Client::public(&Paths {
            config_dir: path.clone().into(),
            state_dir: path.into(),
        })?;
        let end = NaiveDate::parse_from_str(
            &std::env::var("YHFOLIO_AUDIT_DATE").unwrap_or_else(|_| "2026-12-29".into()),
            "%Y-%m-%d",
        )
        .map_err(|e| e.to_string())?;
        let mut market = Market::new(&client, end);
        let funds_input = std::env::var("YHFOLIO_AUDIT_FUNDS").ok();
        let mut funds = String::from("ticker,multiple,underlying,kind\n");
        if let Some(path) = funds_input {
            let input = std::fs::read_to_string(path)?;
            for row in input.lines().skip(1) {
                let mut columns = row.splitn(4, ',');
                let (Some(symbol), Some(multiple), Some(underlying)) =
                    (columns.next(), columns.next(), columns.next())
                else {
                    return Err(format!("invalid row: {row}").into());
                };
                let multiple: f64 = multiple.parse()?;
                let underlying = match underlying {
                    "BRK.B" => "BRK-B",
                    "XRP" => "XRP-USD",
                    "ADA" => "ADA-USD",
                    "XLM" => "XLM-USD",
                    "LINK" => "LINK-USD",
                    "NBI" => "^NBI",
                    "IXY" => "^IXY",
                    "IXR" => "^IXR",
                    "IXU" => "^IXU",
                    "IXRE" => "^IXRE",
                    "IXI" => "^IXI",
                    "IXM" => "^IXM",
                    "IXB" => "^IXB",
                    "IXE" => "^IXE",
                    "IXT" => "^IXT",
                    "IXV" => "^IXV",
                    name => name,
                };
                if underlying == "-" {
                    println!("REFUSED {symbol} unavailable (no underlying)");
                    continue;
                }
                market.load(symbol)?;
                market.load(underlying)?;
                let measured = market.fit(symbol, underlying, 12, Interval::Day);
                if measured.is_some_and(|f| tracks(f, multiple)) {
                    let kind = [underlying, symbol]
                        .into_iter()
                        .find_map(|s| {
                            let c = market.get(s)?;
                            type_kind(c.instrument.as_deref(), c.category.as_deref())
                                .or_else(|| name_kind(c.name.as_deref()?))
                        })
                        .unwrap_or(AssetKind::Stock);
                    println!("KEPT {symbol} {:.3}", measured.unwrap().slope);
                    funds.push_str(&format!(
                        "{symbol},{multiple},{underlying},{}\n",
                        kind.name()
                    ));
                } else {
                    let given = measured.map_or_else(
                        || "unavailable".into(),
                        |f| format!("{:.3} ({} returns)", f.slope, f.n),
                    );
                    println!("REFUSED {symbol} {given}");
                }
            }
            if let Ok(output) = std::env::var("YHFOLIO_AUDIT_OUTPUT") {
                std::fs::write(output, funds)?;
            }
        } else {
            market.load("^GSPC")?;
            for symbol in ["NVDA", "AVGO", "TSM", "PLTR", "MU", "LLY", "QQQ"] {
                market.load(symbol)?;
                let beta = |months, interval| {
                    market
                        .fit(symbol, "^GSPC", months, interval)
                        .map(|f| (f.slope, f.n))
                };
                println!(
                    "{symbol}: weekly {:?}; monthly {:?}",
                    beta(24, Interval::Week),
                    beta(60, Interval::Month)
                );
            }
        }
        for warning in market.warnings {
            println!("{warning}");
        }
        Ok(())
    }
}
