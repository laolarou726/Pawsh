//! Per-profile and per-host terminal appearance overrides persistence and
//! [`TerminalSettings`] resolution helpers (`P2.3`).
//!
//! Re-exports the canonical [`AppearanceOverrides`], [`BackgroundImageFit`],
//! [`GlobalAppearanceBaseline`], and [`ResolvedAppearance`] types from `pawsh-core` and adds
//! `[profile_appearances]` persistence for local terminal profiles plus live inheritance
//! integration with [`TerminalSettings`].

use crate::terminal::TerminalSettings;
pub use pawsh_core::{
    AppearanceOverrides, BackgroundImageFit, GlobalAppearanceBaseline, ResolvedAppearance,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Persisted map of per-local-profile appearance overrides stored under
/// `[profile_appearances."<profile-id>"]` in `config.toml`.
///
/// Only profiles with at least one active override are persisted; resetting a profile to
/// "Inherit global" removes its entry cleanly so `config.toml` stays minimal.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct ProfileAppearancesConfig {
    #[schemars(with = "BTreeMap<String, crate::schema::AppearanceOverridesSchema>")]
    pub profiles: BTreeMap<String, AppearanceOverrides>,
}

impl ProfileAppearancesConfig {
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.profiles.values().all(AppearanceOverrides::is_empty)
    }

    /// Looks up overrides for `profile_id` (case-insensitive fallback matching profile IDs).
    #[must_use]
    pub fn get(&self, profile_id: &str) -> Option<&AppearanceOverrides> {
        let trimmed = profile_id.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(exact) = self.profiles.get(trimmed) {
            return (!exact.is_empty()).then_some(exact);
        }
        self.profiles
            .iter()
            .find(|(k, v)| k.eq_ignore_ascii_case(trimmed) && !v.is_empty())
            .map(|(_, v)| v)
    }

    /// Inserts, updates, or removes appearance overrides for `profile_id`.
    ///
    /// Passing `None` or an all-inherit [`AppearanceOverrides`] removes the entry cleanly.
    pub fn set(&mut self, profile_id: impl Into<String>, overrides: Option<AppearanceOverrides>) {
        let key = profile_id.into().trim().to_string();
        if key.is_empty() {
            return;
        }
        // Remove any case-variant duplicate before inserting the normalized key.
        let existing_keys: Vec<String> = self
            .profiles
            .keys()
            .filter(|k| k.eq_ignore_ascii_case(&key) && *k != &key)
            .cloned()
            .collect();
        for stale in existing_keys {
            self.profiles.remove(&stale);
        }
        match overrides.and_then(|ov| ov.normalized()) {
            Some(norm) => {
                self.profiles.insert(key, norm);
            }
            None => {
                self.profiles.remove(&key);
            }
        }
    }

    /// Removes overrides for `profile_id`, returning `true` if an entry existed.
    pub fn remove(&mut self, profile_id: &str) -> bool {
        let trimmed = profile_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        let matching: Vec<String> = self
            .profiles
            .keys()
            .filter(|k| k.eq_ignore_ascii_case(trimmed))
            .cloned()
            .collect();
        let removed = !matching.is_empty();
        for key in matching {
            self.profiles.remove(&key);
        }
        removed
    }

    /// Returns a sanitized copy with blank keys/entries removed and all overrides clamped.
    #[must_use]
    pub fn clamped(&self) -> Self {
        let mut profiles = BTreeMap::new();
        for (raw_id, ov) in &self.profiles {
            let id = raw_id.trim();
            if id.is_empty() {
                continue;
            }
            if let Some(norm) = ov.normalized() {
                profiles.insert(id.to_string(), norm);
            }
        }
        Self { profiles }
    }
}

/// Builds a [`GlobalAppearanceBaseline`] from live global [`TerminalSettings`] and active
/// theme/surface/wallpaper metadata.
#[must_use]
pub fn global_baseline_from_terminal(
    terminal: &TerminalSettings,
    theme_id: impl Into<String>,
    opacity: f32,
    high_contrast: bool,
    background_image: Option<&str>,
    background_image_opacity: f32,
    background_image_fit: BackgroundImageFit,
) -> GlobalAppearanceBaseline {
    GlobalAppearanceBaseline {
        theme_id: theme_id.into(),
        font_family: terminal.font_family.clone(),
        font_size: terminal.font_size,
        line_height: terminal.line_height,
        cursor_shape: terminal.cursor_style,
        cursor_blink: terminal.cursor_blink,
        opacity,
        background_image: background_image
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string),
        background_image_opacity,
        background_image_fit,
        high_contrast,
    }
}

/// Applies a [`ResolvedAppearance`] onto a clone of global [`TerminalSettings`].
///
/// When `resolved.font_family_overridden` is `true`, the overridden primary family is
/// prepended ahead of the global fallback chain so CJK and Nerd Font icon fallbacks remain
/// intact automatically.
#[must_use]
pub fn apply_resolved_to_terminal_settings(
    global: &TerminalSettings,
    resolved: &ResolvedAppearance,
) -> TerminalSettings {
    let mut next = global.clone();
    if resolved.font_family_overridden {
        let mut chain = Vec::with_capacity(2 + global.font_fallbacks.len());
        chain.push(resolved.font_family.clone());
        chain.extend(global.font_chain());
        next.set_font_chain(chain);
    }
    next.font_size = resolved.font_size.clamp(
        TerminalSettings::MIN_FONT_SIZE,
        TerminalSettings::MAX_FONT_SIZE,
    );
    next.line_height = resolved.line_height.clamp(
        TerminalSettings::MIN_LINE_HEIGHT,
        TerminalSettings::MAX_LINE_HEIGHT,
    );
    next.cursor_style = resolved.cursor_shape;
    next.set_cursor_blink(resolved.cursor_blink);
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AppConfig;
    use pawsh_core::CursorShape;

    #[test]
    fn profile_appearances_toml_roundtrip_and_legacy_compat() {
        // Legacy config without `[profile_appearances]` deserializes cleanly.
        let legacy: AppConfig = toml::from_str(
            r"
[terminal]
font_size = 14.0
",
        )
        .expect("legacy config");
        assert!(legacy.profile_appearances.is_empty());

        let mut cfg = legacy;
        cfg.profile_appearances.set(
            "zsh",
            Some(AppearanceOverrides {
                theme: Some("tokyo-night".to_string()),
                font_family: Some("Fira Code".to_string()),
                font_size: Some(15.5),
                line_height: Some(1.35),
                cursor_shape: Some(CursorShape::Beam),
                cursor_blink: Some(false),
                opacity: Some(0.88),
                background_image: Some("~/Pictures/term.png".to_string()),
                background_image_opacity: Some(0.4),
                background_image_fit: Some(BackgroundImageFit::Contain),
            }),
        );
        cfg.profile_appearances
            .set("empty-profile", Some(AppearanceOverrides::default()));
        assert_eq!(cfg.profile_appearances.profiles.len(), 1);

        let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
        let reloaded: AppConfig = toml::from_str(&serialized).expect("reparse config");
        assert_eq!(
            reloaded.profile_appearances.get("ZSH"),
            cfg.profile_appearances.get("zsh")
        );

        // Removing or setting to None clears the profile cleanly.
        let mut updated = reloaded;
        updated.profile_appearances.set("zsh", None);
        assert!(updated.profile_appearances.is_empty());
        let clean_toml = toml::to_string_pretty(&updated).expect("serialize clean");
        assert!(!clean_toml.contains("profile_appearances"));
    }

    #[test]
    fn apply_resolved_to_terminal_settings_prepends_font_and_preserves_fallbacks() {
        let mut global = TerminalSettings::default();
        global.set_font_chain(vec![
            "JetBrains Mono".to_string(),
            "Symbols Nerd Font Mono".to_string(),
            "PingFang SC".to_string(),
        ]);
        global.font_size = 13.5;
        global.line_height = 1.28;
        global.cursor_style = CursorShape::Block;
        global.set_cursor_blink(true);

        let baseline = global_baseline_from_terminal(
            &global,
            "pawsh-obsidian",
            1.0,
            false,
            None,
            0.35,
            BackgroundImageFit::Cover,
        );
        let overrides = AppearanceOverrides {
            font_family: Some("Fira Code".to_string()),
            cursor_shape: Some(CursorShape::Underline),
            cursor_blink: Some(false),
            ..AppearanceOverrides::default()
        };
        let resolved = overrides.resolve(&baseline);
        let applied = apply_resolved_to_terminal_settings(&global, &resolved);

        assert_eq!(applied.font_family, "Fira Code");
        assert!(
            applied
                .font_fallbacks
                .iter()
                .any(|f| f == "Symbols Nerd Font Mono")
        );
        assert!(applied.font_fallbacks.iter().any(|f| f == "PingFang SC"));
        assert!((applied.font_size - 13.5).abs() < 0.001);
        assert_eq!(applied.cursor_style, CursorShape::Underline);
        assert!(!applied.cursor_blink);
    }
}
