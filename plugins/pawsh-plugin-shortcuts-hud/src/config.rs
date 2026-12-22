//! Persistent configuration model for `pawsh.shortcuts_hud`.

use crate::i18n::ShortcutsHudKey;
use gpui_kit::Modifiers;
use serde::{Deserialize, Serialize};

/// Preset hold durations (in milliseconds) exposed in the Shortcuts HUD Preferences tab.
pub const HOLD_DELAY_PRESETS_MS: [u64; 5] = [300, 500, 600, 800, 1000];
/// Minimum supported hold delay in milliseconds.
pub const MIN_HOLD_DELAY_MS: u64 = 250;
/// Maximum supported hold delay in milliseconds.
pub const MAX_HOLD_DELAY_MS: u64 = 2000;
/// Default hold delay in milliseconds (`600ms`, matching macOS CheatSheet / ergonomic hold cadence).
pub const DEFAULT_HOLD_DELAY_MS: u64 = 600;

/// Modifier key (or chord) held alone to reveal the Shortcuts Quick Reference HUD.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldTriggerKey {
    /// Hold `Ctrl` alone.
    Ctrl,
    /// Hold `Alt` (`Option` on macOS) alone.
    Alt,
    /// Hold `⌘` (`Cmd` on macOS) or `Win` / `Super` alone.
    Super,
    /// Hold `Ctrl + Shift` together.
    CtrlShift,
}

#[allow(
    clippy::derivable_impls,
    reason = "Default variant is platform-dependent (Super on macOS, Ctrl elsewhere)"
)]
impl Default for HoldTriggerKey {
    fn default() -> Self {
        #[cfg(target_os = "macos")]
        {
            Self::Super
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self::Ctrl
        }
    }
}

impl HoldTriggerKey {
    /// Ordered variants matching the Preferences segmented control.
    pub const ALL: [Self; 4] = [Self::Ctrl, Self::Alt, Self::Super, Self::CtrlShift];

    pub const fn to_index(self) -> usize {
        match self {
            Self::Ctrl => 0,
            Self::Alt => 1,
            Self::Super => 2,
            Self::CtrlShift => 3,
        }
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Alt,
            2 => Self::Super,
            3 => Self::CtrlShift,
            _ => Self::Ctrl,
        }
    }

    /// Returns `true` iff `modifiers` strictly equals this trigger with no extra modifiers pressed.
    ///
    /// Strict equality guarantees that starting a multi-modifier shortcut (e.g. `Ctrl+Shift+C`
    /// while trigger is `Ctrl`) immediately cancels any pending hold timer.
    #[inline]
    pub const fn matches(self, modifiers: Modifiers) -> bool {
        if modifiers.function {
            return false;
        }
        match self {
            Self::Ctrl => {
                modifiers.control && !modifiers.alt && !modifiers.shift && !modifiers.platform
            }
            Self::Alt => {
                !modifiers.control && modifiers.alt && !modifiers.shift && !modifiers.platform
            }
            Self::Super => {
                !modifiers.control && !modifiers.alt && !modifiers.shift && modifiers.platform
            }
            Self::CtrlShift => {
                modifiers.control && !modifiers.alt && modifiers.shift && !modifiers.platform
            }
        }
    }

    /// Compile-time typed translation key for this trigger option's label in Preferences.
    pub const fn i18n_key(self) -> ShortcutsHudKey {
        match self {
            Self::Ctrl => ShortcutsHudKey::TriggerCtrl,
            Self::Alt => ShortcutsHudKey::TriggerAlt,
            Self::Super => {
                #[cfg(target_os = "macos")]
                {
                    ShortcutsHudKey::TriggerCmd
                }
                #[cfg(target_os = "windows")]
                {
                    ShortcutsHudKey::TriggerWin
                }
                #[cfg(not(any(target_os = "macos", target_os = "windows")))]
                {
                    ShortcutsHudKey::TriggerSuper
                }
            }
            Self::CtrlShift => ShortcutsHudKey::TriggerCtrlShift,
        }
    }

    /// Translation key for this trigger option's label in Preferences.
    pub const fn label_key(self) -> &'static str {
        self.i18n_key().key()
    }

    /// Tactile keycap tokens representing this trigger on the current operating system.
    pub const fn keycap_tokens(self) -> &'static [&'static str] {
        #[cfg(target_os = "macos")]
        {
            match self {
                Self::Ctrl => &["⌃"],
                Self::Alt => &["⌥"],
                Self::Super => &["⌘"],
                Self::CtrlShift => &["⌃", "⇧"],
            }
        }
        #[cfg(target_os = "windows")]
        {
            match self {
                Self::Ctrl => &["Ctrl"],
                Self::Alt => &["Alt"],
                Self::Super => &["Win"],
                Self::CtrlShift => &["Ctrl", "Shift"],
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            match self {
                Self::Ctrl => &["Ctrl"],
                Self::Alt => &["Alt"],
                Self::Super => &["Super"],
                Self::CtrlShift => &["Ctrl", "Shift"],
            }
        }
    }

    /// Compact inline display string (e.g. `"Ctrl"`, `"⌘"`, `"Ctrl+Shift"`).
    pub const fn inline_label(self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            match self {
                Self::Ctrl => "⌃",
                Self::Alt => "⌥",
                Self::Super => "⌘",
                Self::CtrlShift => "⌃⇧",
            }
        }
        #[cfg(target_os = "windows")]
        {
            match self {
                Self::Ctrl => "Ctrl",
                Self::Alt => "Alt",
                Self::Super => "Win",
                Self::CtrlShift => "Ctrl+Shift",
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            match self {
                Self::Ctrl => "Ctrl",
                Self::Alt => "Alt",
                Self::Super => "Super",
                Self::CtrlShift => "Ctrl+Shift",
            }
        }
    }
}

/// Plugin settings persisted under `[plugins.settings."pawsh.shortcuts_hud"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShortcutsHudConfig {
    /// Enable revealing the Shortcuts HUD by holding the configured modifier trigger key.
    pub enabled: bool,
    /// Modifier key (or chord) held alone to trigger the Shortcuts HUD.
    pub trigger_key: HoldTriggerKey,
    /// Continuous hold duration in milliseconds before the HUD appears (`250..=2000`).
    pub hold_delay_ms: u64,
    /// Also include active commands that currently do not have a keyboard shortcut.
    pub show_unbound_commands: bool,
}

impl Default for ShortcutsHudConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            trigger_key: HoldTriggerKey::default(),
            hold_delay_ms: DEFAULT_HOLD_DELAY_MS,
            show_unbound_commands: false,
        }
    }
}

impl ShortcutsHudConfig {
    /// Clamps numeric fields strictly into valid ergonomic bounds.
    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            trigger_key: self.trigger_key,
            hold_delay_ms: self
                .hold_delay_ms
                .clamp(MIN_HOLD_DELAY_MS, MAX_HOLD_DELAY_MS),
            show_unbound_commands: self.show_unbound_commands,
        }
    }

    /// Parses settings from optional plugin TOML table, falling back cleanly to defaults.
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        raw.and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
            .clamped()
    }

    /// Serializes clamped settings into a `toml::Value` for `HostAction::SavePluginConfig`.
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Returns the index in [`HOLD_DELAY_PRESETS_MS`] closest to `self.hold_delay_ms`.
    pub fn hold_delay_preset_index(&self) -> usize {
        HOLD_DELAY_PRESETS_MS
            .iter()
            .enumerate()
            .min_by_key(|(_, ms)| self.hold_delay_ms.abs_diff(**ms))
            .map_or(2, |(idx, _)| idx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrips_and_clamps_bounds() {
        let legacy = ShortcutsHudConfig::from_toml(None);
        assert!(legacy.enabled);
        assert_eq!(legacy.hold_delay_ms, DEFAULT_HOLD_DELAY_MS);
        assert!(!legacy.show_unbound_commands);

        let custom = ShortcutsHudConfig {
            enabled: false,
            trigger_key: HoldTriggerKey::Alt,
            hold_delay_ms: 40,
            show_unbound_commands: true,
        };
        let toml_val = custom.to_toml();
        let reloaded = ShortcutsHudConfig::from_toml(Some(&toml_val));
        assert!(!reloaded.enabled);
        assert_eq!(reloaded.trigger_key, HoldTriggerKey::Alt);
        assert_eq!(reloaded.hold_delay_ms, MIN_HOLD_DELAY_MS);
        assert!(reloaded.show_unbound_commands);

        let huge = ShortcutsHudConfig {
            hold_delay_ms: 99_999,
            ..Default::default()
        };
        assert_eq!(huge.clamped().hold_delay_ms, MAX_HOLD_DELAY_MS);
    }

    #[test]
    fn trigger_key_matching_is_strict_and_rejects_extra_modifiers() {
        let ctrl_only = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let ctrl_shift = Modifiers {
            control: true,
            shift: true,
            ..Modifiers::default()
        };
        let ctrl_alt = Modifiers {
            control: true,
            alt: true,
            ..Modifiers::default()
        };
        let ctrl_fn = Modifiers {
            control: true,
            function: true,
            ..Modifiers::default()
        };

        assert!(HoldTriggerKey::Ctrl.matches(ctrl_only));
        assert!(!HoldTriggerKey::Ctrl.matches(ctrl_shift));
        assert!(!HoldTriggerKey::Ctrl.matches(ctrl_alt));
        assert!(!HoldTriggerKey::Ctrl.matches(ctrl_fn));
        assert!(!HoldTriggerKey::Ctrl.matches(Modifiers::default()));

        assert!(HoldTriggerKey::CtrlShift.matches(ctrl_shift));
        assert!(!HoldTriggerKey::CtrlShift.matches(ctrl_only));
        assert!(!HoldTriggerKey::CtrlShift.matches(ctrl_alt));

        let super_only = Modifiers {
            platform: true,
            ..Modifiers::default()
        };
        assert!(HoldTriggerKey::Super.matches(super_only));
        assert!(!HoldTriggerKey::Alt.matches(super_only));
    }

    #[test]
    fn hold_delay_preset_index_picks_nearest_option() {
        for (idx, &ms) in HOLD_DELAY_PRESETS_MS.iter().enumerate() {
            let cfg = ShortcutsHudConfig {
                hold_delay_ms: ms,
                ..Default::default()
            };
            assert_eq!(cfg.hold_delay_preset_index(), idx);
        }
        let custom = ShortcutsHudConfig {
            hold_delay_ms: 560,
            ..Default::default()
        };
        assert_eq!(custom.hold_delay_preset_index(), 2); // 600ms is closer than 500ms
    }
}
