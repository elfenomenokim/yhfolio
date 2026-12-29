//! Using the library instead of the command: the holdings of a portfolio and the preview of adding
//! a symbol to it. It only reads.
//!
//! `cargo run --example overview -- PORTFOLIO SYMBOL`, after `yhfolio login`.
use yhfolio::{Config, Paths, Result, Session};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(portfolio), Some(symbol)) = (args.next(), args.next()) else {
        return Err("usage: overview PORTFOLIO SYMBOL".into());
    };
    let paths = Paths::from_env()?;
    let config = Config::load(&paths)?;
    // A debug build can be pointed at a stand-in on this computer, as the tests do.
    let stub = std::env::var("YHFOLIO_STUB")
        .ok()
        .filter(|_| cfg!(debug_assertions));
    let mut session = Session::open_at(&paths, &config, config.profile(), stub.as_deref())?;

    let found = session.holdings(&portfolio)?;
    println!("{} cash {:?}", found.portfolio.name, found.portfolio.cash);
    for holding in &found.holdings {
        println!("{} {}", holding.symbol, holding.shares);
    }
    let dividends = session.dividends(&portfolio)?;
    println!("gross dividends {}", dividends.total_gross.round_dp(2));

    let plan = session.plan_add_symbol(&portfolio, &symbol)?;
    if plan.present {
        println!("{symbol} is listed already");
    } else {
        // `session.apply_add_symbol(plan)` would write it and read it back.
        println!("{symbol} could be added; nothing was written");
    }
    Ok(())
}
