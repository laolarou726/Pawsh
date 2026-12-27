//! Persisted Pawsh command history, fish-style ghost text, Ctrl+R mode, and privacy settings
//! stored under `[history]` in `config.toml`.

use pawsh_core::{
    DEFAULT_MAX_HISTORY_ENTRIES, HistoryPrivacyPolicy, MAX_HISTORY_ENTRIES, MIN_HISTORY_ENTRIES,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Controls how Pawsh handles `Ctrl+R` inside primary-screen terminal panes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CtrlRMode {
    /// Intercept `Ctrl+R` on the primary screen to open Pawsh's fuzzy History Search overlay
    /// (default). Never intercepts inside alternate-screen TUIs (`vim`, `less`, `htop`).
    #[default]
    Intercept,
    /// Pass `Ctrl+R` straight through to the underlying shell / PTY (e.g. bash/zsh/atuin).
    Off,
}

impl CtrlRMode {
    pub const ALL: [Self; 2] = [Self::Intercept, Self::Off];

    #[inline]
    #[must_use]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Intercept => 0,
            Self::Off => 1,
        }
    }

    #[inline]
    #[must_use]
    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Off,
            _ => Self::Intercept,
        }
    }

    #[inline]
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Intercept => "intercept",
            Self::Off => "off",
        }
    }
}

const fn default_true() -> bool {
    true
}

const fn default_max_entries() -> usize {
    DEFAULT_MAX_HISTORY_ENTRIES
}

/// Core command history preferences persisted under `[history]` in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct HistorySettings {
    /// Enable automatic OSC 133 command recording into Pawsh's local `redb` history store.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Enable fish-style inline dimmed ghost text autosuggestions at the shell prompt.
    #[serde(default = "default_true")]
    pub ghost_text_enabled: bool,
    /// Controls whether `Ctrl+R` opens Pawsh's fuzzy history overlay (`"intercept"`) or passes
    /// directly through to the shell (`"off"`).
    #[serde(default)]
    pub ctrl_r_mode: CtrlRMode,
    /// Maximum history entries retained in `history.redb` before pruning oldest entries
    /// (`100..=1_000_000`, default `100_000`).
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,
    /// Skip recording commands whose raw input starts with an ASCII space `' '` (default `true`).
    #[serde(default = "default_true")]
    pub ignore_space_prefix: bool,
    /// User-configurable regex patterns; matching commands are never recorded.
    #[serde(default)]
    pub exclude_patterns: Vec<String>,
}

impl Default for HistorySettings {
    fn default() -> Self {
        Self {
            enabled: true,
            ghost_text_enabled: true,
            ctrl_r_mode: CtrlRMode::Intercept,
            max_entries: DEFAULT_MAX_HISTORY_ENTRIES,
            ignore_space_prefix: true,
            exclude_patterns: Vec::new(),
        }
    }
}

impl HistorySettings {
    /// Returns a sanitized/clamped copy with bounded `max_entries` and trimmed non-empty patterns.
    #[must_use]
    pub fn clamped(&self) -> Self {
        let mut patterns = Vec::with_capacity(self.exclude_patterns.len());
        for pat in &self.exclude_patterns {
            let trimmed = pat.trim();
            if !trimmed.is_empty() && !patterns.iter().any(|p: &String| p == trimmed) {
                patterns.push(trimmed.to_string());
            }
        }
        Self {
            enabled: self.enabled,
            ghost_text_enabled: self.ghost_text_enabled,
            ctrl_r_mode: self.ctrl_r_mode,
            max_entries: self
                .max_entries
                .clamp(MIN_HISTORY_ENTRIES, MAX_HISTORY_ENTRIES),
            ignore_space_prefix: self.ignore_space_prefix,
            exclude_patterns: patterns,
        }
    }

    /// Compiles a live [`HistoryPrivacyPolicy`] from these settings (never panics on invalid regexes).
    #[must_use]
    pub fn to_privacy_policy(&self) -> HistoryPrivacyPolicy {
        HistoryPrivacyPolicy::new_lossy(
            self.enabled,
            self.ignore_space_prefix,
            &self.exclude_patterns,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_settings_defaults_toml_roundtrip_and_clamping() {
        let defaults = HistorySettings::default();
        assert!(defaults.enabled);
        assert!(defaults.ghost_text_enabled);
        assert_eq!(defaults.ctrl_r_mode, CtrlRMode::Intercept);
        assert_eq!(defaults.max_entries, DEFAULT_MAX_HISTORY_ENTRIES);
        assert!(defaults.ignore_space_prefix);
        assert_eq!(defaults.exclude_patterns, Vec::<String>::new());

        let raw = r#"
[history]
enabled = true
ghost_text_enabled = false
ctrl_r_mode = "off"
max_entries = 5
ignore_space_prefix = false
exclude_patterns = [" ^secret ", "", "^secret", "vault\\s+kv"]
"#;
        let cfg: crate::AppConfig = toml::from_str(raw).expect("parse history config");
        let clamped = cfg.clamped();
        assert!(!clamped.history.ghost_text_enabled);
        assert_eq!(clamped.history.ctrl_r_mode, CtrlRMode::Off);
        assert_eq!(clamped.history.max_entries, MIN_HISTORY_ENTRIES);
        assert!(!clamped.history.ignore_space_prefix);
        assert_eq!(
            clamped.history.exclude_patterns,
            vec!["^secret".to_string(), r"vault\s+kv".to_string()]
        );

        let serialized = toml::to_string(&clamped).expect("serialize history config");
        let roundtripped: crate::AppConfig =
            toml::from_str(&serialized).expect("reparse history config");
        assert_eq!(roundtripped.history, clamped.history);
    }
}
