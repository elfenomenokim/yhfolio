//! Private, per-profile portfolio settings and commission estimates.
use crate::{Paths, Result, plan::Trade};
use rust_decimal::{Decimal, RoundingStrategy};
use serde_json::Value;
use std::path::Path;
#[cfg(test)]
use std::str::FromStr;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub buy_rate: Decimal,
    pub sell_rate: Decimal,
    pub sell_tax_rate: Decimal,
    pub dividend_tax_rate: Option<Decimal>,
    pub dividend_tax_since: Option<String>,
}

pub fn decimal(value: &Value) -> Result<Decimal> {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    Ok(if text.contains(['e', 'E']) {
        Decimal::from_scientific(&text)?
    } else {
        Decimal::from_str_exact(&text)?
    })
}

pub(crate) fn decimal_number(value: f64) -> Result<Decimal> {
    Ok(Decimal::from_str_exact(&value.to_string())?)
}

pub fn load(paths: &Paths, profile: &str, portfolio: &str) -> Result<Option<Settings>> {
    load_from(&paths.config_dir.join("accounts.json"), profile, portfolio)
}

pub fn load_from(path: &Path, profile: &str, portfolio: &str) -> Result<Option<Settings>> {
    let contents = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let root: Value = serde_json::from_str(&contents)?;
    parse(&root, profile, portfolio)
}

pub fn parse(root: &Value, profile: &str, portfolio: &str) -> Result<Option<Settings>> {
    let v = &root[profile][portfolio];
    if v.is_null() {
        return Ok(None);
    }
    let dividend_tax_rate = if v["dividend_tax_rate"].is_null() {
        None
    } else {
        Some(decimal(&v["dividend_tax_rate"])?)
    };
    let dividend_tax_since = if v["dividend_tax_since"].is_null() {
        None
    } else {
        let day = v["dividend_tax_since"]
            .as_str()
            .ok_or("dividend_tax_since must be a YYYYMMDD string")?;
        if !crate::plan::day(day) {
            return Err(format!("invalid dividend_tax_since date: {day}").into());
        }
        Some(day.to_owned())
    };
    let settings = Settings {
        buy_rate: decimal(&v["buy_rate"])?,
        sell_rate: decimal(&v["sell_rate"])?,
        sell_tax_rate: decimal(&v["sell_tax_rate"])?,
        dividend_tax_rate,
        dividend_tax_since,
    };
    if [
        settings.buy_rate,
        settings.sell_rate,
        settings.sell_tax_rate,
    ]
    .into_iter()
    .chain(settings.dividend_tax_rate)
    .any(|r| r < Decimal::ZERO)
    {
        return Err("negative account rate".into());
    }
    Ok(Some(settings))
}

pub fn estimate(trade: &Trade, settings: &Settings, currency: Option<&str>) -> Result<f64> {
    // Parsing the shortest decimal representation prevents binary float multiplication
    // from deciding which side of a minor-unit boundary the result falls on.
    let amount = decimal_number(trade.quantity)?
        .checked_mul(decimal_number(trade.price)?)
        .ok_or("trade amount is outside decimal range")?;
    let places = match currency {
        Some("KRW" | "JPY" | "CLP" | "VND") => 0,
        _ => 2,
    };
    let sell = trade.kind == "SELL";
    let rate = if sell {
        settings.sell_rate
    } else {
        settings.buy_rate
    };
    let fee = |rate, strategy| -> Result<Decimal> {
        let scaled = amount
            .checked_mul(rate)
            .ok_or("trade fee is outside decimal range")?;
        Ok(scaled.round_dp_with_strategy(places, strategy))
    };
    let commission = fee(rate, RoundingStrategy::ToZero)?;
    let tax = if sell {
        fee(settings.sell_tax_rate, RoundingStrategy::AwayFromZero)?
    } else {
        Decimal::ZERO
    };
    Ok(commission
        .checked_add(tax)
        .ok_or("trade fee is outside decimal range")?
        .to_string()
        .parse()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn commissions_round_down_and_sell_tax_rounds_up() -> Result<()> {
        let s = Settings {
            buy_rate: Decimal::from_str("0.0012")?,
            sell_rate: Decimal::from_str("0.0008")?,
            sell_tax_rate: Decimal::from_str("0.00014")?,
            dividend_tax_rate: None,
            dividend_tax_since: None,
        };
        for (amount, sell, expected) in [
            (8.33, false, 0.0),
            (8.34, false, 0.01),
            (24.99, false, 0.02),
            (25.00, false, 0.03),
            (8.33, true, 0.01),
            (12.50, true, 0.02),
            (81.25, true, 0.08),
            (500.00, true, 0.47),
        ] {
            let t = Trade {
                kind: if sell { "SELL" } else { "BUY" }.into(),
                symbol: "X".into(),
                date: "20261228".into(),
                quantity: 1.0,
                price: amount,
                commission: None,
                note: String::new(),
            };
            assert_eq!(estimate(&t, &s, Some("USD"))?, expected, "{amount}");
        }
        Ok(())
    }

    #[test]
    fn parses_dividend_tax_fields() -> Result<()> {
        let root = json!({
            "prof": {
                "p_41": {
                    "buy_rate": "0.0012",
                    "sell_rate": "0.0008",
                    "sell_tax_rate": "0.00014",
                    "dividend_tax_rate": "0.15",
                    "dividend_tax_since": "20261223"
                },
                "p_57": {
                    "buy_rate": "0.0004",
                    "sell_rate": "0.0004",
                    "sell_tax_rate": "0.0",
                    "dividend_tax_rate": "-0.1"
                },
                "p_68": {
                    "buy_rate": "0.0004",
                    "sell_rate": "0.0004",
                    "sell_tax_rate": "0.0",
                    "dividend_tax_since": "2026-12-23"
                }
            }
        });
        let s = parse(&root, "prof", "p_41")?.unwrap();
        assert_eq!(s.dividend_tax_rate, Some(Decimal::from_str("0.15")?));
        assert_eq!(s.dividend_tax_since.as_deref(), Some("20261223"));
        assert!(parse(&root, "prof", "missing")?.is_none());
        assert!(parse(&root, "prof", "p_57").is_err());
        assert!(parse(&root, "prof", "p_68").is_err());
        Ok(())
    }
}
