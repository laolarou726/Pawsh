//! Persisted configuration schema for `pawsh.search` (`[plugins.settings."pawsh.search"]`).

use serde::{Deserialize, Serialize};

/// User preferences for the Console Search plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchPluginConfig {
    /// Default Case-Sensitive (`Aa`) mode when opening a new search bar.
    pub case_sensitive_default: bool,
    /// Default Whole-Word (`\b`) mode when opening a new search bar.
    pub whole_word_default: bool,
    /// Default Regular Expression (`.*`) mode when opening a new search bar.
    pub use_regex_default: bool,
    /// Wrap around from the last match back to the first (and vice versa).
    pub wrap_around: bool,
    /// Automatically scroll the viewport to the nearest match as you type.
    pub auto_jump_on_type: bool,
}

impl Default for SearchPluginConfig {
    fn default() -> Self {
        Self {
            case_sensitive_default: false,
            whole_word_default: false,
            use_regex_default: false,
            wrap_around: true,
            auto_jump_on_type: true,
        }
    }
}

impl SearchPluginConfig {
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        raw.and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
    }

    pub fn to_toml(self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_config_defaults_and_roundtrips() {
        let legacy = SearchPluginConfig::from_toml(None);
        assert!(!legacy.case_sensitive_default);
        assert!(!legacy.whole_word_default);
        assert!(!legacy.use_regex_default);
        assert!(legacy.wrap_around);
        assert!(legacy.auto_jump_on_type);

        let custom = SearchPluginConfig {
            case_sensitive_default: true,
            whole_word_default: true,
            use_regex_default: true,
            wrap_around: false,
            auto_jump_on_type: false,
        };
        let reloaded = SearchPluginConfig::from_toml(Some(&custom.to_toml()));
        assert_eq!(reloaded, custom);
    }
}
