//! Core UI presentation settings persisted under `[ui]` in `config.toml`.

use crate::app_config::AppConfig;
use pawsh_core::Locale;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Horizontal workspace edge where a collapsible plugin side panel is docked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum SidePanelDock {
    #[default]
    Left,
    Right,
}

impl SidePanelDock {
    pub const ALL: [Self; 2] = [Self::Left, Self::Right];

    /// Returns `true` when docked on the left workspace edge.
    #[inline]
    pub const fn is_left(self) -> bool {
        matches!(self, Self::Left)
    }

    /// Returns `true` when docked on the right workspace edge.
    #[inline]
    pub const fn is_right(self) -> bool {
        matches!(self, Self::Right)
    }

    /// Returns the opposite dock edge (`Left <-> Right`).
    #[inline]
    #[must_use]
    pub const fn toggled(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }

    /// Maps this dock edge to a stable 0-based segmented-control index (`0 = Left`, `1 = Right`).
    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Left => 0,
            Self::Right => 1,
        }
    }

    /// Maps a segmented-control index back to [`SidePanelDock`].
    #[inline]
    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Right,
            _ => Self::Left,
        }
    }

    /// Canonical lowercase identifier used in config files and Core commands.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// Behavior when closing a Pawsh window that still has active terminal sessions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WindowCloseBehavior {
    /// Prompt with a confirmation dialog when active sessions exist in the window.
    #[default]
    ConfirmWhenActive,
    /// Close immediately without showing a confirmation prompt.
    ExitImmediately,
}

/// Controls where active sessions/tabs are displayed in the workbench chrome.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActiveSessionsDisplay {
    /// Show active sessions only in the top titlebar tab strip (default).
    #[default]
    TopTab,
    /// Show active sessions only in the left sidebar list (hides the top tab strip).
    LeftList,
    /// Show active sessions in both the top tab strip and the left sidebar list.
    Both,
}

impl ActiveSessionsDisplay {
    pub const ALL: [Self; 3] = [Self::TopTab, Self::LeftList, Self::Both];

    /// Returns `true` when active sessions should appear in the top titlebar tab area.
    #[inline]
    pub const fn shows_top_tabs(self) -> bool {
        matches!(self, Self::TopTab | Self::Both)
    }

    /// Returns `true` when active sessions should appear in the left sidebar list.
    #[inline]
    pub const fn shows_left_list(self) -> bool {
        matches!(self, Self::LeftList | Self::Both)
    }

    /// Maps this display mode to a stable 0-based segmented-control index (`0 = TopTab`, `1 = LeftList`, `2 = Both`).
    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::TopTab => 0,
            Self::LeftList => 1,
            Self::Both => 2,
        }
    }

    /// Maps a segmented-control index back to [`ActiveSessionsDisplay`].
    #[inline]
    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::LeftList,
            2 => Self::Both,
            _ => Self::TopTab,
        }
    }

    /// Canonical snake_case identifier used in config files and Core commands.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TopTab => "top_tab",
            Self::LeftList => "left_list",
            Self::Both => "both",
        }
    }
}

/// Overall chrome and control spacing density style (`Comfortable` vs `Compact`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiDensity {
    /// Standard spacious chrome and control padding (default).
    #[default]
    Comfortable,
    /// Tighter high-density chrome bars, rows, and controls for extra terminal viewport area.
    Compact,
}

impl UiDensity {
    pub const ALL: [Self; 2] = [Self::Comfortable, Self::Compact];

    /// Returns `true` when compact high-density UI styling is active.
    #[inline]
    pub const fn is_compact(self) -> bool {
        matches!(self, Self::Compact)
    }

    /// Maps this density mode to a stable 0-based segmented-control index (`0 = Comfortable`, `1 = Compact`).
    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Comfortable => 0,
            Self::Compact => 1,
        }
    }

    /// Maps a segmented-control index back to [`UiDensity`].
    #[inline]
    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Compact,
            _ => Self::Comfortable,
        }
    }

    /// Canonical snake_case identifier used in config files and Core commands.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Compact => "compact",
        }
    }

    /// Toggles between `Comfortable` and `Compact`.
    #[inline]
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Comfortable => Self::Compact,
            Self::Compact => Self::Comfortable,
        }
    }
}

/// Navigation layout style for the Preferences / Settings modal (`Flat` vs `SubMenu`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SettingsLayoutMode {
    /// Traditional flat scrollable layout displaying all sections of a category together (default).
    #[default]
    Flat,
    /// macOS System Settings-style secondary sub-menu drill-down for multi-section categories.
    SubMenu,
}

impl SettingsLayoutMode {
    pub const ALL: [Self; 2] = [Self::Flat, Self::SubMenu];

    /// Returns `true` when the macOS-style secondary sub-menu drill-down layout is active.
    #[inline]
    pub const fn is_sub_menu(self) -> bool {
        matches!(self, Self::SubMenu)
    }

    /// Returns `true` when the traditional flat scrollable layout is active.
    #[inline]
    pub const fn is_flat(self) -> bool {
        matches!(self, Self::Flat)
    }

    /// Maps this layout mode to a stable 0-based segmented-control index (`0 = Flat`, `1 = SubMenu`).
    #[inline]
    pub const fn to_index(self) -> usize {
        match self {
            Self::Flat => 0,
            Self::SubMenu => 1,
        }
    }

    /// Maps a segmented-control index back to [`SettingsLayoutMode`].
    #[inline]
    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::SubMenu,
            _ => Self::Flat,
        }
    }

    /// Canonical snake_case identifier used in config files.
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::SubMenu => "sub_menu",
        }
    }

    /// Toggles between `Flat` and `SubMenu`.
    #[inline]
    #[must_use]
    pub const fn toggle(self) -> Self {
        match self {
            Self::Flat => Self::SubMenu,
            Self::SubMenu => Self::Flat,
        }
    }
}

const fn default_ui_scale() -> f32 {
    UiSettings::DEFAULT_UI_SCALE
}

/// Persisted core UI preferences (always active even in pure Core mode).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct UiSettings {
    /// Explicit UI language override (`Some(Locale::En)` / `Some(Locale::ZhCn)`), or `None` to follow OS locale.
    #[schemars(with = "Option<crate::schema::LocaleSchema>")]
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
    /// Controls whether active sessions are displayed in the top tab area, left list, or both.
    #[serde(default)]
    pub active_sessions_display: ActiveSessionsDisplay,
    /// Overall UI scale factor (`0.75..=2.0`, default `1.0`) scaling chrome, settings, status
    /// bar, tooltips, and terminal command block pills independently of terminal font size.
    #[serde(default = "default_ui_scale")]
    pub ui_scale: f32,
    /// Chrome and control spacing density (`comfortable` vs `compact`).
    #[serde(default)]
    pub ui_density: UiDensity,
    /// Preferences modal navigation layout (`flat` scrollable sections vs `sub_menu` drill-down).
    #[serde(default)]
    pub settings_layout_mode: SettingsLayoutMode,
    /// Stable IDs of titlebar toolbar buttons explicitly hidden by the user
    /// (e.g. `"core.new_window"`, `"core.always_on_top"`, `"pawsh.ai.toggle"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_titlebar_buttons: Vec<String>,
    /// Per-plugin horizontal side-panel docking edge overrides (`"left"` or `"right"`),
    /// keyed by plugin ID (e.g. `"pawsh.ssh"`, `"pawsh.history"`, `"pawsh.sftp"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin_panel_docks: BTreeMap<String, SidePanelDock>,
}

impl Default for UiSettings {
    fn default() -> Self {
        Self {
            locale: None,
            oobe_completed: false,
            reduce_motion: None,
            window_close_behavior: WindowCloseBehavior::default(),
            active_sessions_display: ActiveSessionsDisplay::default(),
            ui_scale: Self::DEFAULT_UI_SCALE,
            ui_density: UiDensity::default(),
            settings_layout_mode: SettingsLayoutMode::default(),
            hidden_titlebar_buttons: Vec::new(),
            plugin_panel_docks: BTreeMap::new(),
        }
    }
}

impl UiSettings {
    /// Minimum allowed overall UI scale factor (`75%`).
    pub const MIN_UI_SCALE: f32 = 0.75;
    /// Maximum allowed overall UI scale factor (`200%`).
    pub const MAX_UI_SCALE: f32 = 2.0;
    /// Default overall UI scale factor (`100%`).
    pub const DEFAULT_UI_SCALE: f32 = 1.0;
    /// Increment step used by zoom controls and the scaling slider (`5%`).
    pub const UI_SCALE_STEP: f32 = 0.05;
    /// Curated one-click UI scale presets.
    pub const UI_SCALE_PRESETS: [f32; 7] = [0.85, 1.0, 1.15, 1.25, 1.5, 1.75, 2.0];

    /// Clamps a raw UI scale factor into `[MIN_UI_SCALE, MAX_UI_SCALE]`, replacing non-finite
    /// values with [`Self::DEFAULT_UI_SCALE`] and rounding to the nearest `0.01`.
    #[inline]
    pub fn clamp_ui_scale(scale: f32) -> f32 {
        if !scale.is_finite() {
            return Self::DEFAULT_UI_SCALE;
        }
        let clamped = scale.clamp(Self::MIN_UI_SCALE, Self::MAX_UI_SCALE);
        (clamped * 100.0).round() / 100.0
    }

    /// Returns the sanitized overall UI scale factor (`0.75..=2.0`).
    #[inline]
    pub fn resolved_ui_scale(&self) -> f32 {
        Self::clamp_ui_scale(self.ui_scale)
    }

    /// Returns the resolved overall UI scale expressed as an integer percentage (`75..=200`).
    #[inline]
    pub fn ui_scale_percent(&self) -> u16 {
        let pct = (self.resolved_ui_scale() * 100.0)
            .round()
            .clamp(75.0, 200.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped finite percentage in 75.0..=200.0 fits cleanly in u16"
        )]
        {
            pct as u16
        }
    }

    /// Normalizes a list of hidden titlebar button IDs (trims, drops empty entries, sorts, deduplicates).
    pub fn normalize_hidden_titlebar_buttons(ids: &[String]) -> Vec<String> {
        let mut out: Vec<String> = ids
            .iter()
            .map(|id| id.trim())
            .filter(|id| !id.is_empty())
            .map(ToString::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// Returns `true` when `button_id` is explicitly hidden from the titlebar.
    #[inline]
    pub fn is_titlebar_button_hidden(&self, button_id: &str) -> bool {
        let trimmed = button_id.trim();
        !trimmed.is_empty() && self.hidden_titlebar_buttons.iter().any(|id| id == trimmed)
    }

    /// Returns `true` when `button_id` is visible in the titlebar.
    #[inline]
    pub fn is_titlebar_button_visible(&self, button_id: &str) -> bool {
        !self.is_titlebar_button_hidden(button_id)
    }

    /// Sets whether `button_id` is visible in the titlebar.
    ///
    /// Returns `false` when `button_id` is blank or no state change occurred.
    pub fn set_titlebar_button_visible(&mut self, button_id: &str, visible: bool) -> bool {
        let trimmed = button_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut normalized = Self::normalize_hidden_titlebar_buttons(&self.hidden_titlebar_buttons);
        let was_hidden = normalized.iter().any(|id| id == trimmed);
        if visible {
            if !was_hidden {
                return false;
            }
            normalized.retain(|id| id != trimmed);
        } else {
            if was_hidden {
                return false;
            }
            normalized.push(trimmed.to_string());
            normalized.sort();
            normalized.dedup();
        }
        let changed = self.hidden_titlebar_buttons != normalized;
        self.hidden_titlebar_buttons = normalized;
        changed
    }

    /// Restores all hidden titlebar buttons to visible.
    ///
    /// Returns `true` when at least one button was previously hidden.
    pub fn reset_hidden_titlebar_buttons(&mut self) -> bool {
        if self.hidden_titlebar_buttons.is_empty() {
            return false;
        }
        self.hidden_titlebar_buttons.clear();
        true
    }

    /// Normalizes `plugin_panel_docks` by trimming plugin ID keys and dropping blank entries.
    pub fn normalize_plugin_panel_docks(
        docks: &BTreeMap<String, SidePanelDock>,
    ) -> BTreeMap<String, SidePanelDock> {
        let mut out = BTreeMap::new();
        for (k, &v) in docks {
            let trimmed = k.trim();
            if !trimmed.is_empty() {
                out.insert(trimmed.to_string(), v);
            }
        }
        out
    }

    /// Resolves the effective [`SidePanelDock`] for `plugin_id`, falling back to `default_dock`.
    #[inline]
    pub fn effective_panel_dock(
        &self,
        plugin_id: &str,
        default_dock: SidePanelDock,
    ) -> SidePanelDock {
        let trimmed = plugin_id.trim();
        if trimmed.is_empty() {
            return default_dock;
        }
        self.plugin_panel_docks
            .get(trimmed)
            .copied()
            .unwrap_or(default_dock)
    }

    /// Sets the horizontal dock edge override for `plugin_id`.
    ///
    /// Returns `false` when `plugin_id` is blank or no state change occurred.
    pub fn set_plugin_panel_dock(&mut self, plugin_id: &str, dock: SidePanelDock) -> bool {
        let trimmed = plugin_id.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.plugin_panel_docks.get(trimmed).copied() == Some(dock) {
            return false;
        }
        self.plugin_panel_docks.insert(trimmed.to_string(), dock);
        true
    }

    /// Resets all custom per-plugin side-panel dock overrides back to plugin defaults.
    ///
    /// Returns `true` when at least one override was cleared.
    pub fn reset_plugin_panel_docks(&mut self) -> bool {
        if self.plugin_panel_docks.is_empty() {
            return false;
        }
        self.plugin_panel_docks.clear();
        true
    }

    /// Returns a copy with `ui_scale` clamped to safe bounds and `hidden_titlebar_buttons` /
    /// `plugin_panel_docks` normalized.
    #[inline]
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            locale: self.locale,
            oobe_completed: self.oobe_completed,
            reduce_motion: self.reduce_motion,
            window_close_behavior: self.window_close_behavior,
            active_sessions_display: self.active_sessions_display,
            ui_scale: self.resolved_ui_scale(),
            ui_density: self.ui_density,
            settings_layout_mode: self.settings_layout_mode,
            hidden_titlebar_buttons: Self::normalize_hidden_titlebar_buttons(
                &self.hidden_titlebar_buttons,
            ),
            plugin_panel_docks: Self::normalize_plugin_panel_docks(&self.plugin_panel_docks),
        }
    }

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
        assert_eq!(def.active_sessions_display, ActiveSessionsDisplay::TopTab);
        assert_eq!(def.ui_density, UiDensity::Comfortable);
        assert_eq!(def.settings_layout_mode, SettingsLayoutMode::Flat);
        assert_eq!(def.hidden_titlebar_buttons, Vec::<String>::new());
        assert!(def.plugin_panel_docks.is_empty());
        assert!(def.is_first_run());

        let mut docks = BTreeMap::new();
        docks.insert("pawsh.ssh".to_string(), SidePanelDock::Right);
        docks.insert("pawsh.history".to_string(), SidePanelDock::Left);
        let zh = UiSettings {
            locale: Some(Locale::ZhCn),
            oobe_completed: true,
            reduce_motion: Some(true),
            window_close_behavior: WindowCloseBehavior::ExitImmediately,
            active_sessions_display: ActiveSessionsDisplay::LeftList,
            ui_scale: 1.25,
            ui_density: UiDensity::Compact,
            settings_layout_mode: SettingsLayoutMode::SubMenu,
            hidden_titlebar_buttons: vec![
                "core.always_on_top".to_string(),
                "pawsh.ai.toggle".to_string(),
            ],
            plugin_panel_docks: docks,
        };
        let toml_str = toml::to_string(&zh).unwrap();
        assert!(toml_str.contains("zh-CN"));
        assert!(toml_str.contains("oobe_completed = true"));
        assert!(toml_str.contains("reduce_motion = true"));
        assert!(toml_str.contains("window_close_behavior = \"exit_immediately\""));
        assert!(toml_str.contains("active_sessions_display = \"left_list\""));
        assert!(toml_str.contains("ui_scale = 1.25"));
        assert!(toml_str.contains("ui_density = \"compact\""));
        assert!(toml_str.contains("settings_layout_mode = \"sub_menu\""));
        assert!(toml_str.contains("hidden_titlebar_buttons"));
        assert!(toml_str.contains("plugin_panel_docks"));
        let parsed: UiSettings = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed, zh);
        assert_eq!(
            parsed.effective_panel_dock("pawsh.ssh", SidePanelDock::Left),
            SidePanelDock::Right
        );
        assert_eq!(
            parsed.effective_panel_dock("pawsh.history", SidePanelDock::Right),
            SidePanelDock::Left
        );
        assert_eq!(
            parsed.effective_panel_dock("pawsh.sftp", SidePanelDock::Right),
            SidePanelDock::Right
        );
        assert_eq!(parsed.resolved_locale(), Locale::ZhCn);
        assert!(!parsed.is_first_run());
        assert_eq!(parsed.reduce_motion, Some(true));
        assert_eq!(
            parsed.window_close_behavior,
            WindowCloseBehavior::ExitImmediately
        );
        assert_eq!(
            parsed.active_sessions_display,
            ActiveSessionsDisplay::LeftList
        );
        assert_eq!(parsed.ui_scale_percent(), 125);
        assert_eq!(parsed.ui_density, UiDensity::Compact);
        assert_eq!(parsed.settings_layout_mode, SettingsLayoutMode::SubMenu);
        assert!(parsed.is_titlebar_button_hidden("pawsh.ai.toggle"));
        assert!(!parsed.is_titlebar_button_visible("core.always_on_top"));
        assert!(parsed.is_titlebar_button_visible("core.new_window"));
    }

    #[test]
    fn hidden_titlebar_buttons_normalize_toggle_reset_and_omit_when_empty() {
        let legacy: AppConfig = toml::from_str("[ui]\nlocale = \"en\"\n").unwrap();
        assert_eq!(legacy.ui.hidden_titlebar_buttons, Vec::<String>::new());
        let encoded_empty = toml::to_string(&legacy.ui).unwrap();
        assert!(!encoded_empty.contains("hidden_titlebar_buttons"));

        let mut ui = UiSettings::default();
        assert!(!ui.set_titlebar_button_visible("   ", false));
        assert!(!ui.set_titlebar_button_visible("core.new_window", true));
        assert!(ui.set_titlebar_button_visible("pawsh.ai.toggle", false));
        assert!(!ui.set_titlebar_button_visible("pawsh.ai.toggle", false));
        assert!(ui.set_titlebar_button_visible(" core.always_on_top ", false));
        assert_eq!(
            ui.hidden_titlebar_buttons,
            vec![
                "core.always_on_top".to_string(),
                "pawsh.ai.toggle".to_string(),
            ]
        );
        assert!(ui.set_titlebar_button_visible("core.always_on_top", true));
        assert_eq!(
            ui.hidden_titlebar_buttons,
            vec!["pawsh.ai.toggle".to_string()]
        );
        assert!(ui.reset_hidden_titlebar_buttons());
        assert!(!ui.reset_hidden_titlebar_buttons());
        assert_eq!(ui.hidden_titlebar_buttons, Vec::<String>::new());

        let dirty = UiSettings {
            hidden_titlebar_buttons: vec![
                "  pawsh.sftp.toggle ".to_string(),
                String::new(),
                "   ".to_string(),
                "core.new_window".to_string(),
                "pawsh.sftp.toggle".to_string(),
            ],
            ..UiSettings::default()
        };
        assert_eq!(
            dirty.clamped().hidden_titlebar_buttons,
            vec![
                "core.new_window".to_string(),
                "pawsh.sftp.toggle".to_string(),
            ]
        );
    }

    #[test]
    fn ui_density_defaults_comfortable_and_roundtrips() {
        let legacy: AppConfig = toml::from_str("[ui]\nlocale = \"en\"\n").unwrap();
        assert_eq!(legacy.ui.ui_density, UiDensity::Comfortable);
        assert!(!legacy.ui.ui_density.is_compact());
        assert_eq!(UiDensity::Comfortable.toggle(), UiDensity::Compact);
        assert_eq!(UiDensity::Compact.toggle(), UiDensity::Comfortable);
        assert_eq!(UiDensity::from_index(0), UiDensity::Comfortable);
        assert_eq!(UiDensity::from_index(1), UiDensity::Compact);
        assert_eq!(UiDensity::Comfortable.as_str(), "comfortable");
        assert_eq!(UiDensity::Compact.as_str(), "compact");

        let mut cfg = legacy;
        cfg.ui.ui_density = UiDensity::Compact;
        let encoded = toml::to_string(&cfg).unwrap();
        let decoded: AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.ui.ui_density, UiDensity::Compact);
        assert!(decoded.ui.ui_density.is_compact());
    }

    #[test]
    fn settings_layout_mode_defaults_flat_for_legacy_toml_and_roundtrips() {
        let legacy: AppConfig = toml::from_str("[ui]\nlocale = \"en\"\n").unwrap();
        assert_eq!(legacy.ui.settings_layout_mode, SettingsLayoutMode::Flat);
        assert!(legacy.ui.settings_layout_mode.is_flat());
        assert!(!legacy.ui.settings_layout_mode.is_sub_menu());

        assert_eq!(
            SettingsLayoutMode::Flat.toggle(),
            SettingsLayoutMode::SubMenu
        );
        assert_eq!(
            SettingsLayoutMode::SubMenu.toggle(),
            SettingsLayoutMode::Flat
        );
        assert_eq!(SettingsLayoutMode::from_index(0), SettingsLayoutMode::Flat);
        assert_eq!(
            SettingsLayoutMode::from_index(1),
            SettingsLayoutMode::SubMenu
        );
        assert_eq!(SettingsLayoutMode::from_index(99), SettingsLayoutMode::Flat);
        assert_eq!(SettingsLayoutMode::Flat.to_index(), 0);
        assert_eq!(SettingsLayoutMode::SubMenu.to_index(), 1);
        assert_eq!(SettingsLayoutMode::Flat.as_str(), "flat");
        assert_eq!(SettingsLayoutMode::SubMenu.as_str(), "sub_menu");

        for (idx, mode) in SettingsLayoutMode::ALL.iter().copied().enumerate() {
            assert_eq!(mode.to_index(), idx);
            assert_eq!(SettingsLayoutMode::from_index(idx), mode);
            let mut cfg = legacy.clone();
            cfg.ui.settings_layout_mode = mode;
            let encoded = toml::to_string(&cfg).unwrap();
            let decoded: AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.ui.settings_layout_mode, mode);
            assert_eq!(decoded.ui.clamped().settings_layout_mode, mode);
        }
    }

    #[test]
    fn ui_scale_defaults_to_one_and_clamps_non_finite_and_out_of_range() {
        let legacy: AppConfig = toml::from_str("[ui]\nlocale = \"en\"\n").unwrap();
        assert!((legacy.ui.ui_scale - 1.0).abs() < f32::EPSILON);
        assert_eq!(legacy.ui.ui_scale_percent(), 100);

        assert_eq!(UiSettings::clamp_ui_scale(f32::NAN), 1.0);
        assert_eq!(UiSettings::clamp_ui_scale(f32::INFINITY), 1.0);
        assert_eq!(UiSettings::clamp_ui_scale(0.1), UiSettings::MIN_UI_SCALE);
        assert_eq!(UiSettings::clamp_ui_scale(5.0), UiSettings::MAX_UI_SCALE);
        assert_eq!(UiSettings::clamp_ui_scale(1.254), 1.25);

        let clamped = UiSettings {
            ui_scale: 3.5,
            ..UiSettings::default()
        }
        .clamped();
        assert_eq!(clamped.ui_scale, 2.0);
        assert_eq!(clamped.ui_scale_percent(), 200);
    }

    #[test]
    fn active_sessions_display_defaults_top_tab_and_roundtrips_all_modes() {
        let legacy: AppConfig = toml::from_str("[ui]\nlocale = \"en\"\n").unwrap();
        assert_eq!(
            legacy.ui.active_sessions_display,
            ActiveSessionsDisplay::TopTab
        );
        assert!(legacy.ui.active_sessions_display.shows_top_tabs());
        assert!(!legacy.ui.active_sessions_display.shows_left_list());

        for (idx, mode) in ActiveSessionsDisplay::ALL.iter().copied().enumerate() {
            assert_eq!(mode.to_index(), idx);
            assert_eq!(ActiveSessionsDisplay::from_index(idx), mode);
            let mut cfg = legacy.clone();
            cfg.ui.active_sessions_display = mode;
            let encoded = toml::to_string(&cfg).unwrap();
            let decoded: AppConfig = toml::from_str(&encoded).unwrap();
            assert_eq!(decoded.ui.active_sessions_display, mode);
        }

        assert!(!ActiveSessionsDisplay::LeftList.shows_top_tabs());
        assert!(ActiveSessionsDisplay::LeftList.shows_left_list());
        assert!(ActiveSessionsDisplay::Both.shows_top_tabs());
        assert!(ActiveSessionsDisplay::Both.shows_left_list());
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

    #[test]
    fn side_panel_dock_roundtrips_normalizes_and_is_backward_compatible() {
        // Legacy config without `plugin_panel_docks` loads cleanly and omits the empty table on save.
        let legacy: AppConfig = toml::from_str("[ui]\nlocale = \"en\"\n").unwrap();
        assert!(legacy.ui.plugin_panel_docks.is_empty());
        let encoded_empty = toml::to_string(&legacy.ui).unwrap();
        assert!(!encoded_empty.contains("plugin_panel_docks"));

        // Enum helpers & serde lowercase format.
        assert!(SidePanelDock::Left.is_left());
        assert!(!SidePanelDock::Left.is_right());
        assert!(SidePanelDock::Right.is_right());
        assert_eq!(SidePanelDock::Left.toggled(), SidePanelDock::Right);
        assert_eq!(SidePanelDock::Right.toggled(), SidePanelDock::Left);
        assert_eq!(SidePanelDock::from_index(0), SidePanelDock::Left);
        assert_eq!(SidePanelDock::from_index(1), SidePanelDock::Right);
        assert_eq!(SidePanelDock::Left.to_index(), 0);
        assert_eq!(SidePanelDock::Right.to_index(), 1);
        assert_eq!(SidePanelDock::Left.as_str(), "left");
        assert_eq!(SidePanelDock::Right.as_str(), "right");

        // Mutators, normalization, and roundtrip.
        let mut ui = UiSettings::default();
        assert!(!ui.set_plugin_panel_dock("   ", SidePanelDock::Right));
        assert!(ui.set_plugin_panel_dock(" pawsh.ssh ", SidePanelDock::Right));
        assert!(!ui.set_plugin_panel_dock("pawsh.ssh", SidePanelDock::Right));
        assert!(ui.set_plugin_panel_dock("pawsh.history", SidePanelDock::Left));
        assert_eq!(
            ui.effective_panel_dock("pawsh.ssh", SidePanelDock::Left),
            SidePanelDock::Right
        );
        assert_eq!(
            ui.effective_panel_dock("pawsh.history", SidePanelDock::Right),
            SidePanelDock::Left
        );
        assert_eq!(
            ui.effective_panel_dock("pawsh.containers", SidePanelDock::Left),
            SidePanelDock::Left
        );

        let mut cfg = legacy;
        cfg.ui = ui.clone();
        let encoded = toml::to_string(&cfg).unwrap();
        assert!(encoded.contains("\"pawsh.ssh\" = \"right\""));
        assert!(encoded.contains("\"pawsh.history\" = \"left\""));
        let decoded: AppConfig = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded.ui.plugin_panel_docks, ui.plugin_panel_docks);

        let mut dirty = UiSettings::default();
        dirty
            .plugin_panel_docks
            .insert("  ".to_string(), SidePanelDock::Right);
        dirty
            .plugin_panel_docks
            .insert(" pawsh.sftp ".to_string(), SidePanelDock::Left);
        let cleaned = dirty.clamped();
        assert_eq!(cleaned.plugin_panel_docks.len(), 1);
        assert_eq!(
            cleaned.plugin_panel_docks.get("pawsh.sftp"),
            Some(&SidePanelDock::Left)
        );

        assert!(ui.reset_plugin_panel_docks());
        assert!(!ui.reset_plugin_panel_docks());
        assert!(ui.plugin_panel_docks.is_empty());
    }
}
