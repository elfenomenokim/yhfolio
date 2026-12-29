//! config.json: whose profile, which sign-in method and which note texts.
use crate::{Paths, Result};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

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
        let config: Self = serde_json::from_str(text)?;
        // Without the symbol, one entry would count as the tax of every dividend of that day.
        if !config.notes.dividend_tax.contains("{symbol}") {
            return Err("notes.dividend_tax must contain {symbol}".into());
        }
        if config.notes.cash_correction.is_empty() {
            return Err("notes.cash_correction is empty".into());
        }
        Ok(config)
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
