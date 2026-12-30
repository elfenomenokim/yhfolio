//! Reads and edits Yahoo Finance portfolios with the signed-in person's cookies, through the
//! interface Yahoo's own site uses. Nothing here prints: every call returns data or an [`Error`].
//!
//! A change is two calls. `plan_*` reads and says what would be written; `apply_*` takes that
//! plan, writes it and reads it back. A plan that is not applied writes nothing.
//!
//! ```no_run
//! # fn main() -> yhfolio::Result<()> {
//! use yhfolio::{Config, Paths, Session};
//! let paths = Paths::from_env()?;
//! let config = Config::load(&paths)?;
//! let mut session = Session::open(&paths, &config, config.profile())?;
//! let plan = session.plan_add_symbol("p_41", "FERN")?;
//! println!("already held: {}", plan.present);
//! session.apply_add_symbol(plan)?;
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]

mod cdp;
mod changes;
mod client;
mod config;
mod dividends;
mod error;
mod files;
mod login;
mod market;
mod plan;
mod rebalance;
pub mod returns;
mod risk;
mod session;
mod settings;
pub mod tax;
mod types;
mod window;

pub use changes::*;
pub use config::{
    Assumptions, Config, FundAssumption, Method, Notes, ProfileConfig, SymbolSettings,
};
pub use dividends::Dividend;
pub use error::{Error, LoginFailure, Result};
pub use files::{Paths, check_profile_name, save_private};
pub use login::{
    CookieSource, LoginReport, OpenCli, cookie_source, login, login_checked, saved_method,
};
pub use market::{AssetKind, FxRate, MarketText};
pub use plan::{
    Broker, Cash, CheckReport, Orders, ShareCount, ShareDiff, TaxedDividend, Trade, UnpaidCheck,
    UnpaidDividend, day,
};
pub use rebalance::{Rebalance, TargetBasis, TargetResult, TradeSize};
pub use risk::{Confirmation, Exposure, HoldingRisk, Risk, RiskOptions};
pub use session::{
    Balance, Check, Dividends, Holdings, Plan, Quote, Session, WriteProgress, WriteProgressSnapshot,
};
pub use types::{Portfolio, Position, Transaction, View, Worth};
pub use window::{DEFAULT_WAIT_SECONDS, Window, find_browser};

impl Session {
    /// Daily closes and corporate actions from the same public day cache used for risk.
    /// An explicit Yahoo refusal still stops the caller; unavailable history is not fabricated.
    pub fn history(&self, symbol: &str) -> Result<Option<returns::Series>> {
        let symbol = market::symbol(symbol)?;
        match self.client.history_chart(&symbol) {
            Ok(doc) => Ok(returns::Series::from_chart(&doc).ok()),
            Err(error) if error.ends_the_session() => Err(error),
            Err(_) => Ok(None),
        }
    }

    /// Read transactions' listing histories or currency charts in bounded public batches.
    pub fn histories(
        &self,
        symbols: &std::collections::BTreeSet<String>,
        first: chrono::NaiveDate,
    ) -> Result<returns::Market> {
        let first = (first - chrono::Days::new(14))
            .and_time(chrono::NaiveTime::MIN)
            .and_utc()
            .timestamp();
        let normalized = symbols
            .iter()
            .map(|ticker| market::symbol(ticker))
            .collect::<Result<_>>()?;
        Ok(self
            .client
            .public_batch(normalized, |symbol| {
                self.client.history_chart_from(symbol, Some(first))
            })?
            .into_iter()
            .filter_map(|(symbol, result)| {
                let series = returns::Series::from_chart(&result.ok()?).ok()?;
                Some((symbol, series))
            })
            .collect())
    }

    /// Settle what `returns` compares with: the symbol the person chose, or what each traded
    /// symbol tracks, judged as `risk` judges it. Reads public Yahoo pages only.
    pub fn compare_with(
        &mut self,
        input: &mut returns::Input,
        chosen: Option<&str>,
    ) -> crate::Result<()> {
        if let Some(text) = chosen {
            input.benchmark = Some(market::symbol(text)?);
            return Ok(());
        }
        let traded = input.trades.iter().map(|t| t.symbol.as_str());
        let traded: std::collections::BTreeSet<String> = traded
            .filter(|s| market::symbol(s).is_ok_and(|same| same == *s))
            .map(str::to_owned)
            .collect();
        // The histories the report reads come first, so nothing is asked for twice. A symbol
        // Yahoo has none for (delisted) is left to its listing.
        let first = input.first_day();
        let symbols: Vec<String> = self.histories(&traded, first)?.into_keys().collect();
        let mut market = market::Market::new(&self.client, input.today);
        market.classify(&self.config, &symbols.iter().cloned().collect())?;
        let mut tracked = Vec::new();
        for symbol in symbols {
            if market.kind(&symbol) != market::AssetKind::Stock {
                input.tracks.insert(symbol, returns::Region::NotStock);
                continue;
            }
            let chain = market.chain(&self.config, &symbol, true)?;
            let underlying = chain.last().map_or(&symbol, |link| &link.0).clone();
            tracked.push((symbol, underlying));
        }
        let underlyings = tracked.iter().map(|t| t.1.clone()).collect();
        self.histories(&underlyings, first)?;
        market.load_many(underlyings, false)?;
        for (symbol, underlying) in tracked {
            let chart = market.get(&underlying);
            let listing = chart.and_then(|c| c.market.as_deref());
            let korea = underlying == symbol && chart.is_some_and(|c| c.korea);
            let region = returns::Region::of(&underlying, listing, korea);
            input.tracks.insert(symbol, region);
        }
        Ok(())
    }

    /// Reuse the already retrieved portfolio snapshot for recorded cash entries.
    pub fn cash_from_snapshot(portfolio: &Portfolio) -> Result<Vec<Transaction>> {
        Ok(session::cash_rows(&portfolio.raw)?
            .into_iter()
            .map(Transaction::new)
            .collect())
    }

    /// Read the selected portfolios and estimate benchmark sensitivity. No change is sent.
    pub fn risk(&mut self, options: RiskOptions<'_>) -> Result<Risk> {
        self.risk_with_assumptions(options, &Assumptions::new())
    }

    /// Apply the person's settings to just this risk report.
    pub fn risk_with_assumptions(
        &mut self,
        options: RiskOptions<'_>,
        assumptions: &Assumptions,
    ) -> Result<Risk> {
        risk::run(self, options, assumptions)
    }

    /// Size hypothetical trades. No change is sent and no order is placed.
    pub fn rebalance(
        &mut self,
        portfolio: &str,
        targets: &[String],
        capital: Option<f64>,
        fractional: bool,
    ) -> Result<Rebalance> {
        self.rebalance_with_basis(
            portfolio,
            targets,
            capital,
            fractional,
            TargetBasis::ValueWeight,
        )
    }

    /// Explicitly choose whether target percentages are value weights or underlying exposures.
    pub fn rebalance_with_basis(
        &mut self,
        portfolio: &str,
        targets: &[String],
        capital: Option<f64>,
        fractional: bool,
        basis: TargetBasis,
    ) -> Result<Rebalance> {
        self.rebalance_with_assumptions(
            portfolio,
            targets,
            capital,
            fractional,
            basis,
            &Assumptions::new(),
        )
    }

    /// Apply the person's settings to just this target-share calculation.
    pub fn rebalance_with_assumptions(
        &mut self,
        portfolio: &str,
        targets: &[String],
        capital: Option<f64>,
        fractional: bool,
        basis: TargetBasis,
        assumptions: &Assumptions,
    ) -> Result<Rebalance> {
        rebalance::run(
            self,
            portfolio,
            targets,
            capital,
            fractional,
            basis,
            assumptions,
        )
    }
}
