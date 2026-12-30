//! config.json: whose profile, which sign-in method and which note texts.
use crate::{
    Paths, Result,
    files::private_dir,
    market::{AssetKind, symbol},
};
use rmcp::schemars;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{ErrorKind, Write},
    path::PathBuf,
};

/// How a sign-in is taken.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    Opencli,
    Window,
    File,
}

impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Self::Opencli => "opencli",
            Self::Window => "window",
            Self::File => "file",
        }
    }
}

impl std::str::FromStr for Method {
    type Err = String;
    fn from_str(text: &str) -> std::result::Result<Self, String> {
        [Self::Opencli, Self::Window, Self::File]
            .into_iter()
            .find(|m| m.name() == text)
            .ok_or_else(|| format!("{text} is not opencli, window or file"))
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProfileConfig {
    pub login: Option<Method>,
    /// The cookie export used by the `file` method.
    pub file: Option<PathBuf>,
}

/// The texts of the cash entries that `check` writes and recognises.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notes {
    /// `{symbol}` and `{ex_date}` are filled in.
    pub dividend_tax: String,
    pub cash_correction: String,
}

impl Default for Notes {
    fn default() -> Self {
        Self {
            dividend_tax: "Dividend tax {symbol} {ex_date}".to_owned(),
            cash_correction: "Cash correction".to_owned(),
        }
    }
}

/// User-supplied fields, for one call or to remember locally.
#[derive(Clone, Debug, Default, Deserialize, Serialize, schemars::JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FundAssumption {
    /// Yahoo ticker the fund tracks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underlying: Option<String>,
    /// Exposure multiplier, negative for an inverse fund.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiple: Option<f64>,
    /// Stock or macro (e.g. bonds, commodities, currencies, or crypto).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<AssetKind>,
    /// Beta to use instead of Yahoo returns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beta: Option<f64>,
}

pub type Assumptions = BTreeMap<String, FundAssumption>;

impl FundAssumption {
    fn is_empty(&self) -> bool {
        self.underlying.is_none()
            && self.multiple.is_none()
            && self.kind.is_none()
            && self.beta.is_none()
    }

    pub fn from_flags(flags: &[String], json: Option<&str>) -> Result<Assumptions> {
        let mut items = match json {
            Some(json) => serde_json::from_str(json)?,
            None => Assumptions::new(),
        };
        for item in flags {
            let (ticker, text) = item.split_once('=').ok_or("use --assume SYMBOL=UNDERLYING, SYMBOL=UNDERLYING*2, SYMBOL=macro, or SYMBOL=beta:1.1")?;
            let fund = items.entry(symbol(ticker)?).or_default();
            if let Some(beta) = text.strip_prefix("beta:") {
                fund.beta = Some(beta.parse()?);
            } else if let Ok(kind) = text.parse::<AssetKind>() {
                fund.kind = Some(kind);
            } else if let Some((underlying, multiple)) = text.split_once('*') {
                fund.underlying = Some(symbol(underlying)?);
                fund.multiple = Some(multiple.parse()?);
            } else {
                fund.underlying = Some(symbol(text)?);
            }
        }
        Ok(items)
    }
}

/// Optional settings for a Yahoo symbol, shared by risk and target-share calculations.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SymbolSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub beta: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multiple: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underlying: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<AssetKind>,
}

impl SymbolSettings {
    pub(crate) fn has_details(&self) -> bool {
        self.beta.is_some()
            || self.underlying.is_some()
            || self.multiple.is_some()
            || self.kind.is_some()
            || self.proxy.is_some()
    }

    fn overlay(mut self, other: &FundAssumption) -> Self {
        self.beta = other.beta.or(self.beta);
        self.multiple = other.multiple.or(self.multiple);
        self.underlying = other.underlying.clone().or(self.underlying);
        self.kind = other.kind.or(self.kind);
        self
    }

    fn validate(&mut self, name: &str) -> Result<()> {
        for text in [&mut self.underlying, &mut self.proxy]
            .into_iter()
            .flatten()
        {
            *text = symbol(text)?;
        }
        if self.multiple.is_some_and(|m| !m.is_finite() || m == 0.0)
            || self.beta.is_some_and(|b| !b.is_finite())
            || self.underlying.as_deref() == Some(name)
        {
            return Err(format!("{name}: beta must be finite, the multiple finite and nonzero, and the underlying a different ticker").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub profile: Option<String>,
    /// The method of profiles that name none.
    pub login: Option<Method>,
    pub profiles: BTreeMap<String, ProfileConfig>,
    pub notes: Notes,
    /// The browser of the `window` method, when it is not found by itself.
    pub browser: Option<PathBuf>,
    pub symbols: BTreeMap<String, SymbolSettings>,
}

impl Config {
    /// The built-in defaults when there is no file.
    pub fn load(paths: &Paths) -> Result<Self> {
        let path = paths.config_dir.join("config.json");
        match std::fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text).map_err(|e| format!("{}: {e}", path.display()).into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn parse(text: &str) -> Result<Self> {
        let mut config: Self = serde_json::from_str(text)?;
        let mut symbols = BTreeMap::new();
        for (name, mut settings) in std::mem::take(&mut config.symbols) {
            let name = symbol(&name)?;
            settings.validate(&name)?;
            if symbols.insert(name.clone(), settings).is_some() {
                return Err(format!("duplicate symbol settings for {name}").into());
            }
        }
        config.symbols = symbols;
        // Without the symbol, one entry would count as the tax of every dividend of that day.
        if !config.notes.dividend_tax.contains("{symbol}") {
            return Err("notes.dividend_tax must contain {symbol}".into());
        }
        if config.notes.cash_correction.is_empty() {
            return Err("notes.cash_correction is empty".into());
        }
        Ok(config)
    }

    pub(crate) fn with_assumptions(&self, items: &Assumptions) -> Result<(Self, Assumptions)> {
        let mut config = self.clone();
        let mut normalized = Assumptions::new();
        for (ticker, item) in items {
            let ticker = symbol(ticker)?;
            if item.is_empty() {
                continue;
            }
            let mut item = item.clone();
            item.underlying = item.underlying.as_deref().map(symbol).transpose()?;
            let slot = config.symbols.entry(ticker.clone()).or_default();
            let mut merged = slot.clone().overlay(&item);
            merged.validate(&ticker)?;
            *slot = merged;
            if normalized.insert(ticker.clone(), item).is_some() {
                return Err(format!("duplicate assumptions for {ticker}").into());
            }
        }
        Ok((config, normalized))
    }

    /// Merge supplied fields or remove the entry without changing Yahoo.
    pub fn update_symbol(
        paths: &Paths,
        ticker: &str,
        update: Option<&FundAssumption>,
    ) -> Result<Self> {
        let ticker = symbol(ticker)?;
        if update.is_some_and(FundAssumption::is_empty) {
            return Err("give at least one of --underlying, --multiple, --kind, or --beta".into());
        }
        let dir = &paths.config_dir;
        private_dir(dir)?;
        let path = dir.join("config.json");
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(".symbols.lock"))?;
        lock.lock()?;
        let original = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => "{}".into(),
            Err(e) => return Err(e.into()),
        };
        let config =
            Self::parse(&original).map_err(|e| format!("{}: {e}; not changed", path.display()))?;
        if update.is_none() && !config.symbols.contains_key(&ticker) {
            return Ok(config);
        }
        let mut doc: Value = serde_json::from_str(&original)?;
        let symbols = doc
            .as_object_mut()
            .ok_or("config.json must be an object")?
            .entry("symbols")
            .or_insert_with(|| Value::Object(Default::default()))
            .as_object_mut()
            .ok_or("symbols must be an object")?;
        let original_key = symbols
            .keys()
            .find(|key| symbol(key).as_ref().is_ok_and(|key| key == &ticker))
            .cloned();
        let key = original_key.unwrap_or_else(|| ticker.clone());
        if let Some(update) = update {
            let mut update = update.clone();
            update.underlying = update.underlying.as_deref().map(symbol).transpose()?;
            config
                .symbols
                .get(&ticker)
                .cloned()
                .unwrap_or_default()
                .overlay(&update)
                .validate(&ticker)?;
            let entry = symbols
                .entry(key)
                .or_insert_with(|| Value::Object(Default::default()))
                .as_object_mut()
                .ok_or("symbol settings must be an object")?;
            let Value::Object(patch) = serde_json::to_value(update)? else {
                unreachable!()
            };
            entry.extend(patch);
        } else {
            symbols.remove(&key);
        }
        let revised = serde_json::to_string_pretty(&doc)? + "\n";
        let validated = Self::parse(&revised)?;
        let part = dir.join(format!(".config-symbols-{}.tmp", std::process::id()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&part)?;
        let written = file
            .write_all(revised.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(e) = written.and_then(|()| fs::rename(&part, &path)) {
            let _ = fs::remove_file(part);
            return Err(e.into());
        }
        Ok(validated)
    }

    pub fn profile(&self) -> &str {
        self.profile.as_deref().unwrap_or("default")
    }

    /// The configured method of a profile; `window` when nothing is set.
    pub fn method(&self, profile: &str) -> Method {
        self.profiles
            .get(profile)
            .and_then(|p| p.login)
            .or(self.login)
            .unwrap_or(Method::Window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_set_means_neutral_and_window() -> Result<()> {
        let empty = Config::parse("{}")?;
        assert_eq!(
            (empty.profile(), empty.method("default")),
            ("default", Method::Window)
        );
        assert_eq!(empty.notes.cash_correction, "Cash correction");
        let example = Config::parse(include_str!("../config.example.json"))?;
        assert_eq!(example.method(example.profile()), Method::Window);
        assert!(Config::parse(r#"{"notes": {"dividend_tax": "tax {ex_date}"}}"#).is_err());
        assert!(Config::parse(r#"{"profil": "x"}"#).is_err());
        Ok(())
    }
}
