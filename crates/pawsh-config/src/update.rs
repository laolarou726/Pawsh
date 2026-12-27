//! Persisted auto-update preferences under `[update]` in `config.toml`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Release track checked by the GitHub Releases auto-updater.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Prerelease,
}

impl UpdateChannel {
    /// Ordered list of all supported release channels.
    pub const ALL: [Self; 2] = [Self::Stable, Self::Prerelease];
}

/// Core auto-update settings persisted in `config.toml` under `[update]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UpdateSettings {
    /// Whether Pawsh checks for updates automatically in the background.
    pub auto_check: bool,
    /// Release channel to follow (`stable` or `prerelease`).
    pub channel: UpdateChannel,
    /// Minimum hours between automatic background update checks (clamped to `1..=720`).
    pub check_interval_hours: u32,
    /// Optional version string dismissed by the user (e.g. `"0.2.0"`).
    pub skipped_version: Option<String>,
    /// Unix epoch seconds of the most recent completed update check.
    pub last_checked_epoch_secs: Option<u64>,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            channel: UpdateChannel::Stable,
            check_interval_hours: Self::DEFAULT_CHECK_INTERVAL_HOURS,
            skipped_version: None,
            last_checked_epoch_secs: None,
        }
    }
}

impl UpdateSettings {
    pub const MIN_CHECK_INTERVAL_HOURS: u32 = 1;
    pub const MAX_CHECK_INTERVAL_HOURS: u32 = 720;
    pub const DEFAULT_CHECK_INTERVAL_HOURS: u32 = 24;

    /// Returns a sanitized copy with interval bounds clamped and empty skipped version cleared.
    pub fn clamped(&self) -> Self {
        let skipped_version = self
            .skipped_version
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Self {
            auto_check: self.auto_check,
            channel: self.channel,
            check_interval_hours: self.check_interval_hours.clamp(
                Self::MIN_CHECK_INTERVAL_HOURS,
                Self::MAX_CHECK_INTERVAL_HOURS,
            ),
            skipped_version,
            last_checked_epoch_secs: self.last_checked_epoch_secs,
        }
    }

    /// Returns `true` when an automatic background check should run at `now_epoch_secs`.
    pub fn is_check_due(&self, now_epoch_secs: u64) -> bool {
        if !self.auto_check {
            return false;
        }
        let Some(last) = self.last_checked_epoch_secs else {
            return true;
        };
        let interval_secs = u64::from(self.check_interval_hours.clamp(
            Self::MIN_CHECK_INTERVAL_HOURS,
            Self::MAX_CHECK_INTERVAL_HOURS,
        )) * 3600;
        now_epoch_secs.saturating_sub(last) >= interval_secs
    }

    /// Returns `true` if `version` matches `skipped_version` (ignoring whitespace and leading `v`/`V`).
    pub fn is_version_skipped(&self, version: &str) -> bool {
        let Some(skipped) = self.skipped_version.as_deref() else {
            return false;
        };
        let norm_skipped = normalize_version_str(skipped);
        let norm_candidate = normalize_version_str(version);
        !norm_skipped.is_empty() && norm_skipped.eq_ignore_ascii_case(norm_candidate)
    }
}

#[inline]
fn normalize_version_str(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_config::AppConfig;

    #[test]
    fn update_settings_defaults_and_roundtrip() {
        let def = UpdateSettings::default();
        assert!(def.auto_check);
        assert_eq!(def.channel, UpdateChannel::Stable);
        assert_eq!(def.check_interval_hours, 24);
        assert!(def.skipped_version.is_none());
        assert!(def.last_checked_epoch_secs.is_none());

        let custom = UpdateSettings {
            auto_check: false,
            channel: UpdateChannel::Prerelease,
            check_interval_hours: 168,
            skipped_version: Some("0.2.0-beta.1".to_string()),
            last_checked_epoch_secs: Some(1_700_000_000),
        };
        let encoded = toml::to_string(&custom).unwrap();
        assert!(encoded.contains("channel = \"prerelease\""));
        let decoded: UpdateSettings = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, custom);
    }

    #[test]
    fn legacy_config_without_update_section_uses_defaults() {
        let cfg: AppConfig = toml::from_str("[terminal]\nfont_size = 13.0\n").unwrap();
        assert_eq!(cfg.update, UpdateSettings::default());
    }

    #[test]
    fn clamped_sanitizes_interval_and_blank_skipped_version() {
        let low = UpdateSettings {
            check_interval_hours: 0,
            skipped_version: Some("   ".to_string()),
            ..UpdateSettings::default()
        };
        let low_c = low.clamped();
        assert_eq!(
            low_c.check_interval_hours,
            UpdateSettings::MIN_CHECK_INTERVAL_HOURS
        );
        assert!(low_c.skipped_version.is_none());

        let high = UpdateSettings {
            check_interval_hours: 99_999,
            skipped_version: Some("  v0.3.0  ".to_string()),
            ..UpdateSettings::default()
        };
        let high_c = high.clamped();
        assert_eq!(
            high_c.check_interval_hours,
            UpdateSettings::MAX_CHECK_INTERVAL_HOURS
        );
        assert_eq!(high_c.skipped_version.as_deref(), Some("v0.3.0"));
    }

    #[test]
    fn is_check_due_respects_auto_check_and_interval() {
        let mut s = UpdateSettings::default();
        assert!(s.is_check_due(10_000));

        s.last_checked_epoch_secs = Some(10_000);
        assert!(!s.is_check_due(10_000 + 24 * 3600 - 1));
        assert!(s.is_check_due(10_000 + 24 * 3600));
        // Clock skew backward should not trigger an immediate storm
        assert!(!s.is_check_due(9_000));

        s.auto_check = false;
        assert!(!s.is_check_due(10_000 + 999 * 3600));
    }

    #[test]
    fn is_version_skipped_ignores_leading_v_case_and_whitespace() {
        let s = UpdateSettings {
            skipped_version: Some(" v0.2.0-Beta.1 ".to_string()),
            ..UpdateSettings::default()
        };
        assert!(s.is_version_skipped("0.2.0-beta.1"));
        assert!(s.is_version_skipped("V0.2.0-BETA.1"));
        assert!(!s.is_version_skipped("0.2.0"));
        assert!(!UpdateSettings::default().is_version_skipped("0.2.0"));
    }
}
