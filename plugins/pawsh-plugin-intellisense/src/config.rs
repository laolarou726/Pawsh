//! Persisted configuration schema for `pawsh.intellisense`.
//!
//! Stored under `[plugins.settings."pawsh.intellisense"]` in Pawsh's `config.toml`.
//! All newly added keys default safely via `#[serde(default)]` so pre-v1.12 configs upgrade
//! seamlessly with zero user intervention.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Default manifest URL for the opt-in checksum-verified Community Fig Spec Pack.
pub const DEFAULT_COMMUNITY_PACK_MANIFEST_URL: &str =
    "https://github.com/laolarou726/Pawsh/releases/latest/download/community-specs-manifest.json";

/// Persisted plugin config key for OS/distro/`$PATH` filtering (defaults to `true`).
pub const CONFIG_KEY_FILTER_BY_ENVIRONMENT: &str = "filter_by_environment";
/// Persisted plugin config key for live dynamic context providers (defaults to `true`).
pub const CONFIG_KEY_ENABLE_LIVE_CONTEXT: &str = "enable_live_context";
/// Persisted plugin config key for command signature and parameter hints (defaults to `true`).
pub const CONFIG_KEY_SHOW_PARAMETER_HINTS: &str = "show_parameter_hints";
/// Persisted plugin config key for external Fig/withfig JSON specs (defaults to `true`).
pub const CONFIG_KEY_ENABLE_FIG_SPECS: &str = "enable_fig_specs";
/// Persisted plugin config key for the configurable community spec pack manifest URL.
pub const CONFIG_KEY_COMMUNITY_PACK_MANIFEST_URL: &str = "community_pack_manifest_url";

/// Maximum permitted length for a configured manifest URL string.
pub const MAX_MANIFEST_URL_LEN: usize = 1024;

/// Default subdirectory under Pawsh's `<config_root>` storing user & community Fig JSON specs.
pub const COMPLETIONS_DIR_NAME: &str = "completions";

/// Subdirectory under `<config_root>/completions/` reserved for the checksum-verified community pack.
pub const COMMUNITY_PACK_SUBDIR: &str = "community";

fn default_true() -> bool {
    true
}

fn default_max_visible_items() -> usize {
    8
}

fn default_min_prefix_chars() -> usize {
    2
}

fn default_remote_path_cache_ttl_secs() -> u64 {
    IntelliSenseConfig::DEFAULT_REMOTE_PATH_CACHE_TTL_SECS
}

fn default_community_pack_manifest_url() -> String {
    DEFAULT_COMMUNITY_PACK_MANIFEST_URL.to_string()
}

/// Persisted configuration stored under `[plugins.settings."pawsh.intellisense"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntelliSenseConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub auto_trigger: bool,
    #[serde(default = "default_max_visible_items")]
    pub max_visible_items: usize,
    #[serde(default = "default_true")]
    pub enable_specs: bool,
    /// Load external Fig/withfig `.json` completion specs from `<config>/completions/`
    /// as a fallback behind native Rust specs.
    #[serde(default = "default_true")]
    pub enable_fig_specs: bool,
    #[serde(default = "default_true")]
    pub enable_history: bool,
    #[serde(default = "default_true")]
    pub enable_paths: bool,
    /// Enable debounced, TTL-cached remote POSIX path completion over SFTP/exec on SSH sessions.
    #[serde(default = "default_true")]
    pub enable_remote_paths: bool,
    /// Opt-in lazy read-only remote shell history ingestion over SFTP per SSH session.
    #[serde(default)]
    pub enable_remote_history: bool,
    /// Cache TTL (seconds) for remote SFTP/exec directory listings.
    #[serde(default = "default_remote_path_cache_ttl_secs")]
    pub remote_path_cache_ttl_secs: u64,
    #[serde(default = "default_true")]
    pub show_descriptions: bool,
    #[serde(default = "default_min_prefix_chars")]
    pub min_prefix_chars: usize,
    /// Filter commands & history by active OS, Linux distro, shell dialect, and `$PATH`.
    #[serde(default = "default_true")]
    pub filter_by_environment: bool,
    /// Enable live contextual providers (CWD folders, Git, SSH, Cargo/npm/Make targets, `$ENV`).
    #[serde(default = "default_true")]
    pub enable_live_context: bool,
    /// Show top command signature bar and standalone cursor-anchored parameter hint pill.
    #[serde(default = "default_true")]
    pub show_parameter_hints: bool,
    /// Configurable manifest URL for the opt-in checksum-verified Community Spec Pack download.
    #[serde(default = "default_community_pack_manifest_url")]
    pub community_pack_manifest_url: String,
}

impl Default for IntelliSenseConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_trigger: true,
            max_visible_items: default_max_visible_items(),
            enable_specs: true,
            enable_fig_specs: true,
            enable_history: true,
            enable_paths: true,
            enable_remote_paths: true,
            enable_remote_history: false,
            remote_path_cache_ttl_secs: Self::DEFAULT_REMOTE_PATH_CACHE_TTL_SECS,
            show_descriptions: true,
            min_prefix_chars: default_min_prefix_chars(),
            filter_by_environment: true,
            enable_live_context: true,
            show_parameter_hints: true,
            community_pack_manifest_url: default_community_pack_manifest_url(),
        }
    }
}

impl IntelliSenseConfig {
    pub const MIN_VISIBLE_ITEMS: usize = 4;
    pub const MAX_VISIBLE_ITEMS: usize = 16;
    pub const MIN_REMOTE_PATH_CACHE_TTL_SECS: u64 = 1;
    pub const MAX_REMOTE_PATH_CACHE_TTL_SECS: u64 = 60;
    pub const DEFAULT_REMOTE_PATH_CACHE_TTL_SECS: u64 = 8;

    #[must_use]
    pub fn clamped(mut self) -> Self {
        self.max_visible_items = self
            .max_visible_items
            .clamp(Self::MIN_VISIBLE_ITEMS, Self::MAX_VISIBLE_ITEMS);
        self.min_prefix_chars = self.min_prefix_chars.clamp(1, 4);
        self.remote_path_cache_ttl_secs = self.remote_path_cache_ttl_secs.clamp(
            Self::MIN_REMOTE_PATH_CACHE_TTL_SECS,
            Self::MAX_REMOTE_PATH_CACHE_TTL_SECS,
        );
        let trimmed_url = self.community_pack_manifest_url.trim();
        if trimmed_url.is_empty() {
            self.community_pack_manifest_url = default_community_pack_manifest_url();
        } else if trimmed_url.len() > MAX_MANIFEST_URL_LEN {
            self.community_pack_manifest_url =
                trimmed_url.chars().take(MAX_MANIFEST_URL_LEN).collect();
        } else if trimmed_url.len() != self.community_pack_manifest_url.len() {
            self.community_pack_manifest_url = trimmed_url.to_string();
        }
        self
    }

    #[inline]
    #[must_use]
    pub fn remote_path_ttl(&self) -> Duration {
        Duration::from_secs(self.remote_path_cache_ttl_secs.clamp(
            Self::MIN_REMOTE_PATH_CACHE_TTL_SECS,
            Self::MAX_REMOTE_PATH_CACHE_TTL_SECS,
        ))
    }

    #[must_use]
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    #[must_use]
    pub fn to_toml_value(&self) -> toml::Value {
        toml::Value::try_from(self.clone().clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Resolves `<config_root>/completions/` for the given Pawsh configuration root.
#[must_use]
pub fn completions_dir_for_config_root(config_root: &Path) -> PathBuf {
    config_root.join(COMPLETIONS_DIR_NAME)
}

/// Resolves the fallback default `<os_config_dir>/pawsh/completions/` when no explicit
/// `config_root` has been supplied yet.
#[must_use]
pub fn default_completions_dir() -> PathBuf {
    let base = dirs::config_dir()
        .map(|d| d.join("pawsh"))
        .or_else(|| dirs::home_dir().map(|h| h.join(".config").join("pawsh")))
        .unwrap_or_else(|| PathBuf::from(".pawsh"));
    completions_dir_for_config_root(&base)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_upgrades_legacy_toml_with_fig_defaults_and_clamps_manifest_url() {
        let legacy: toml::Value = toml::from_str(
            r"
            enabled = true
            auto_trigger = false
            max_visible_items = 99
            min_prefix_chars = 0
            ",
        )
        .expect("parse legacy config");

        let parsed = IntelliSenseConfig::from_toml(Some(&legacy));
        assert!(parsed.enable_fig_specs);
        assert_eq!(
            parsed.community_pack_manifest_url,
            DEFAULT_COMMUNITY_PACK_MANIFEST_URL
        );
        assert_eq!(
            parsed.max_visible_items,
            IntelliSenseConfig::MAX_VISIBLE_ITEMS
        );
        assert_eq!(parsed.min_prefix_chars, 1);

        let custom = IntelliSenseConfig {
            enable_fig_specs: false,
            community_pack_manifest_url: "  https://mirror.example.com/manifest.json  ".to_string(),
            ..IntelliSenseConfig::default()
        };
        let rt = IntelliSenseConfig::from_toml(Some(&custom.to_toml_value()));
        assert!(!rt.enable_fig_specs);
        assert_eq!(
            rt.community_pack_manifest_url,
            "https://mirror.example.com/manifest.json"
        );
    }
}
