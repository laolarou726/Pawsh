//! Core UI presentation settings persisted under `[ui]` in `config.toml`.

use crate::app_config::AppConfig;
use pawsh_core::Locale;
use serde::{Deserialize, Serialize};

/// Behavior when closing a Pawsh window that still has active terminal sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCloseBehavior {
    /// Prompt with a confirmation dialog when active sessions exist in the window.
    #[default]
    ConfirmWhenActive,
    /// Close immediately without showing a confirmation prompt.
    ExitImmediately,
}

/// Persisted core UI preferences (always active even in pure Core mode).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UiSettings {
    /// Explicit UI language override (`Some(Locale::En)` / `Some(Locale::ZhCn)`), or `None` to follow OS locale.
    pub locale: Option<Locale>,
    /// Whether the Out-of-Box Experience (OOBE) first-run setup wizard has been completed or skipped.
    ///
    /// Defaults to `false` for backward compatibility with older `config.toml` files;
    /// startup launch orchestration can combine [`AppConfig::is_first_run`] with config
    /// file existence and `--oobe` / `--skip-oobe` CLI switches.
    #[serde(default)]
    pub oobe_completed: bool,
    /// Optional Core-level reduced-motion override (`Some(true)` forces reduced motion even
    /// without plugins, `Some(false)` explicitly opts out, `None` defers to OS / `pawsh.motion`).
    #[serde(default)]
    pub reduce_motion: Option<bool>,
    /// Behavior when closing a window with active running terminal sessions.
    #[serde(default)]
    pub window_close_behavior: WindowCloseBehavior,
}

impl UiSettings {
    /// Resolves the active [`Locale`], falling back to [`Locale::detect_system`] when unset.
    #[inline]
    pub fn resolved_locale(&self) -> Locale {
        self.locale.unwrap_or_else(Locale::detect_system)
    }

    /// Returns `true` when the OOBE setup wizard has not yet been completed.
    #[inline]
    pub const fn is_first_run(&self) -> bool {
        !self.oobe_completed
    }
}

impl AppConfig {
    /// Returns `true` when the Out-of-Box Experience (OOBE) setup wizard has not yet been completed.
    #[inline]
    pub const fn is_first_run(&self) -> bool {
        !self.ui.oobe_completed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_settings_serde_roundtrip_and_default() {
        let def = UiSettings::default();
        assert!(def.locale.is_none());
        assert!(!def.oobe_completed);
        assert!(def.reduce_motion.is_none());
        assert_eq!(
            def.window_close_behavior,
            WindowCloseBehavior::ConfirmWhenActive
        );
        assert!(def.is_first_run());

        let zh = UiSettings {
            locale: Some(Locale::ZhCn),
            oobe_completed: true,
            reduce_motion: Some(true),
            window_close_behavior: WindowCloseBehavior::ExitImmediately,
        };
        let toml_str = toml::to_string(&zh).unwrap();
        assert!(toml_str.contains("zh-CN"));
        assert!(toml_str.contains("oobe_completed = true"));
        assert!(toml_str.contains("reduce_motion = true"));
        assert!(toml_str.contains("window_close_behavior = \"exit_immediately\""));
        let parsed: UiSettings = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed, zh);
        assert_eq!(parsed.resolved_locale(), Locale::ZhCn);
        assert!(!parsed.is_first_run());
        assert_eq!(parsed.reduce_motion, Some(true));
        assert_eq!(
            parsed.window_close_behavior,
            WindowCloseBehavior::ExitImmediately
        );
    }

    #[test]
    fn window_close_behavior_defaults_confirm_when_active_for_legacy_toml() {
        let legacy: AppConfig = toml::from_str(
            r#"
[ui]
locale = "en"
oobe_completed = true
"#,
        )
        .unwrap();
        assert_eq!(
            legacy.ui.window_close_behavior,
            WindowCloseBehavior::ConfirmWhenActive
        );

        let mut cfg = legacy;
        cfg.ui.window_close_behavior = WindowCloseBehavior::ExitImmediately;
        let encoded = toml::to_string(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(
            decoded.ui.window_close_behavior,
            WindowCloseBehavior::ExitImmediately
        );
    }

    #[test]
    fn reduce_motion_defaults_none_for_legacy_toml_and_roundtrips() {
        let legacy: AppConfig = toml::from_str(
            r#"
[ui]
locale = "en"
oobe_completed = true
"#,
        )
        .unwrap();
        assert_eq!(legacy.ui.reduce_motion, None);

        let mut cfg = legacy;
        cfg.ui.reduce_motion = Some(false);
        let encoded = toml::to_string(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.ui.reduce_motion, Some(false));
    }

    #[test]
    fn oobe_completed_defaults_false_for_legacy_toml_and_tracks_first_run() {
        // Legacy config missing `oobe_completed` deserializes cleanly with `oobe_completed = false`.
        let legacy: AppConfig = toml::from_str(
            r#"
[ui]
locale = "en"
"#,
        )
        .unwrap();
        assert_eq!(legacy.ui.locale, Some(Locale::En));
        assert!(!legacy.ui.oobe_completed);
        assert!(legacy.is_first_run());

        // Empty config also deserializes as first run.
        let empty: AppConfig = toml::from_str("").unwrap();
        assert!(!empty.ui.oobe_completed);
        assert!(empty.is_first_run());

        // Completed OOBE roundtrips cleanly.
        let mut completed = empty;
        completed.ui.oobe_completed = true;
        assert!(!completed.is_first_run());
        let encoded = toml::to_string(&completed).unwrap();
        let decoded: AppConfig = toml::from_str(&encoded).unwrap();
        assert!(decoded.ui.oobe_completed);
        assert!(!decoded.is_first_run());
    }
}
