//! Portfolios, transactions and views as typed values. `raw` keeps Yahoo's own answer, whole.
use serde::Serialize;
use serde_json::Value;

fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

#[derive(Clone, Debug, Serialize)]
pub struct Position {
    pub id: Option<String>,
    pub symbol: String,
    pub sort_order: Option<i64>,
    #[serde(flatten)]
    pub worth: Worth,
}

/// What Yahoo shows it is worth now, in the portfolio's currency; absent without a holding.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Worth {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shares: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub market_value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_gain: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub day_gain_percent: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_gain: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_gain_percent: Option<f64>,
    /// Share of the portfolio in percent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
}

impl Worth {
    fn new(raw: &Value, position: bool) -> Self {
        let number = |name: &str| raw[name].as_f64();
        Self {
            // A portfolio's own count adds up unlike shares.
            shares: number("quantity").filter(|_| position),
            market_value: number("currentMarketValue"),
            day_gain: number("dailyGain"),
            day_gain_percent: number("dailyPercentGain"),
            total_gain: number("totalGain"),
            total_gain_percent: number("totalPercentGain"),
            weight: number("valueWeight").filter(|_| position),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Portfolio {
    pub id: String,
    pub name: String,
    pub kind: Option<String>,
    pub currency: Option<String>,
    pub cash: Option<f64>,
    pub positions: Vec<Position>,
    /// In `AUTO`, trades can change the cash balance; in `OFF`, only cash entries do.
    pub cash_performance: Option<String>,
    pub in_total: Option<bool>,
    #[serde(flatten)]
    pub worth: Worth,
    #[serde(skip)]
    pub raw: Value,
}

impl Portfolio {
    pub fn is_watchlist(&self) -> bool {
        self.kind.as_deref() == Some("WATCHLIST")
    }

    /// Cash is not available for comparison unless Yahoo returned a balance.
    pub fn has_cash_balance(&self) -> bool {
        self.cash.is_some()
    }

    pub fn cash_currency(&self) -> Option<&str> {
        self.raw["cashCurrency"]
            .as_str()
            .or(self.currency.as_deref())
    }

    pub(crate) fn new(raw: Value) -> Self {
        let positions = raw["positions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| Position {
                id: text(&p["posId"]),
                symbol: p["symbol"].as_str().unwrap_or("?").to_owned(),
                sort_order: p["sortOrder"].as_i64(),
                worth: Worth::new(p, true),
            })
            .collect();
        Self {
            id: raw["pfId"].as_str().unwrap_or("?").to_owned(),
            name: raw["pfName"].as_str().unwrap_or("?").to_owned(),
            kind: text(&raw["pfType"]),
            currency: text(&raw["baseCurrency"]),
            cash: raw["cashPosition"].as_f64(),
            positions,
            cash_performance: text(&raw["cashPerformanceSettings"]["mode"]),
            in_total: raw["includeInTotalCalculation"].as_bool(),
            worth: Worth::new(&raw, false),
            raw,
        }
    }
}

/// A trade or a cash entry. A cash entry has no symbol or price.
#[derive(Clone, Debug, Serialize)]
pub struct Transaction {
    pub id: Option<String>,
    pub position_id: Option<String>,
    pub date: Option<String>,
    pub kind: Option<String>,
    pub symbol: Option<String>,
    /// Shares, or the amount of a cash entry.
    pub quantity: Option<f64>,
    pub price: Option<f64>,
    pub commission: Option<f64>,
    pub currency: Option<String>,
    pub note: Option<String>,
    #[serde(skip)]
    pub raw: Value,
}

impl Transaction {
    pub(crate) fn new(raw: Value) -> Self {
        Self {
            id: text(&raw["id"]),
            position_id: text(&raw["positionId"]),
            date: text(&raw["date"]),
            kind: text(&raw["type"]),
            symbol: text(&raw["symbol"]),
            quantity: raw["quantity"].as_f64(),
            price: raw["pricePerShare"].as_f64(),
            commission: raw["commission"].as_f64(),
            currency: text(&raw["currency"]),
            note: text(&raw["comment"]),
            raw,
        }
    }
}

impl Transaction {
    /// Date, type, symbol, quantity, price, commission, id and note on one line.
    pub fn line(&self) -> String {
        [
            "date",
            "type",
            "symbol",
            "quantity",
            "pricePerShare",
            "commission",
            "id",
            "comment",
        ]
        .map(|name| match &self.raw[name] {
            Value::String(s) => s.clone(),
            Value::Null => "-".into(),
            other => other.to_string(),
        })
        .join("  ")
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct View {
    pub id: String,
    pub name: String,
    pub columns: Vec<String>,
}

impl View {
    /// Id, name and columns on one line.
    pub fn line(&self) -> String {
        format!("{}  {}  {}", self.id, self.name, self.columns.join(","))
    }

    pub(crate) fn new(raw: &Value) -> Self {
        Self {
            id: raw["viewId"].as_str().unwrap_or("?").to_owned(),
            name: raw["viewName"].as_str().unwrap_or("?").to_owned(),
            columns: raw["columns"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(text)
                .collect(),
        }
    }
}
