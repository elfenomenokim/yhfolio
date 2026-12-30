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
mod plan;
mod session;
mod settings;
mod types;
mod window;

pub use changes::*;
pub use config::{Config, Method, Notes, ProfileConfig};
pub use dividends::Dividend;
pub use error::{Error, LoginFailure, Result};
pub use files::{Paths, check_profile_name, save_private};
pub use login::{
    CookieSource, LoginReport, OpenCli, cookie_source, login, login_checked, saved_method,
};
pub use plan::{
    Broker, Cash, CheckReport, Orders, ShareCount, ShareDiff, TaxedDividend, Trade, UnpaidCheck,
    UnpaidDividend, day,
};
pub use session::{
    Balance, Check, Dividends, Holdings, Plan, Quote, Session, WriteProgress, WriteProgressSnapshot,
};
pub use types::{Portfolio, Position, Transaction, View, Worth};
pub use window::{DEFAULT_WAIT_SECONDS, Window, find_browser};
