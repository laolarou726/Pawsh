//! Shared domain state, persisted config, 32-slot color identifiers, transient UI editor state,
//! and plugin-private UI messages for `pawsh.themes`.

use crate::color_math::{HslColor, hsl_to_rgb, parse_hex_lenient, rgb_to_hsl};
use crate::registry::ThemeRegistry;
use gpui::Keystroke;
use pawsh_core::{RgbColor, ThemePalette};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Default built-in theme identifier when none is persisted.
pub const DEFAULT_THEME_ID: &str = "pawsh-obsidian";

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.themes"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemesConfig {
    pub active_theme: String,
}

impl Default for ThemesConfig {
    fn default() -> Self {
        Self {
            active_theme: DEFAULT_THEME_ID.to_string(),
        }
    }
}

impl ThemesConfig {
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(value) = raw else {
            return Self::default();
        };
        match value.clone().try_into::<Self>() {
            Ok(mut cfg) => {
                if cfg.active_theme.trim().is_empty() {
                    cfg.active_theme = DEFAULT_THEME_ID.to_string();
                }
                cfg
            }
            Err(err) => {
                tracing::warn!(?err, "invalid pawsh.themes config; using defaults");
                Self::default()
            }
        }
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

/// Filter category for the `Themes` preset card grid.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ThemeFilter {
    #[default]
    All,
    Dark,
    Light,
    Custom,
}

impl ThemeFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Dark, Self::Light, Self::Custom];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Custom => "Custom",
        }
    }

    pub fn matches(self, theme: &ThemePalette) -> bool {
        match self {
            Self::All => true,
            Self::Dark => !theme.is_light,
            Self::Light => theme.is_light,
            Self::Custom => !theme.builtin,
        }
    }
}

/// Channel slider mode inside the inline Live Color Editor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorSliderMode {
    #[default]
    Rgb,
    Hsl,
}

/// Identifies any of the 32 editable color slots inside a [`ThemePalette`]
/// (10 UI chrome + 6 terminal core + 16 ANSI colors).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorSlotId {
    // 10 UI Chrome tokens
    Bg,
    Surface,
    Elevated,
    Border,
    Text,
    TextMuted,
    Accent,
    Success,
    Warning,
    Danger,

    // 6 Terminal core tokens
    TermBg,
    TermFg,
    Cursor,
    CursorText,
    SelectionBg,
    SelectionFg,

    // 16 ANSI colors (0..=15)
    Ansi(u8),
}

impl ColorSlotId {
    pub const UI_CHROME: [Self; 10] = [
        Self::Bg,
        Self::Surface,
        Self::Elevated,
        Self::Border,
        Self::Text,
        Self::TextMuted,
        Self::Accent,
        Self::Success,
        Self::Warning,
        Self::Danger,
    ];

    pub const TERMINAL_CORE: [Self; 6] = [
        Self::TermBg,
        Self::TermFg,
        Self::Cursor,
        Self::SelectionBg,
        Self::CursorText,
        Self::SelectionFg,
    ];

    pub const ANSI_NORMAL: [Self; 8] = [
        Self::Ansi(0),
        Self::Ansi(1),
        Self::Ansi(2),
        Self::Ansi(3),
        Self::Ansi(4),
        Self::Ansi(5),
        Self::Ansi(6),
        Self::Ansi(7),
    ];

    pub const ANSI_BRIGHT: [Self; 8] = [
        Self::Ansi(8),
        Self::Ansi(9),
        Self::Ansi(10),
        Self::Ansi(11),
        Self::Ansi(12),
        Self::Ansi(13),
        Self::Ansi(14),
        Self::Ansi(15),
    ];

    /// Stable numeric index (`0..32`) for zero-alloc GPUI tuple [`gpui::ElementId`]s.
    pub const fn as_index(self) -> usize {
        match self {
            Self::Bg => 0,
            Self::Surface => 1,
            Self::Elevated => 2,
            Self::Border => 3,
            Self::Text => 4,
            Self::TextMuted => 5,
            Self::Accent => 6,
            Self::Success => 7,
            Self::Warning => 8,
            Self::Danger => 9,
            Self::TermBg => 10,
            Self::TermFg => 11,
            Self::Cursor => 12,
            Self::CursorText => 13,
            Self::SelectionBg => 14,
            Self::SelectionFg => 15,
            Self::Ansi(i) => 16 + (i as usize),
        }
    }

    /// Human-readable display label for the token.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bg => "Window Base",
            Self::Surface => "Chrome Glass",
            Self::Elevated => "Elevated Surface",
            Self::Border => "Border",
            Self::Text => "Primary Text",
            Self::TextMuted => "Muted Text",
            Self::Accent => "Accent",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Danger => "Danger",
            Self::TermBg => "Terminal Bg",
            Self::TermFg => "Terminal Fg",
            Self::Cursor => "Cursor",
            Self::CursorText => "Cursor Text",
            Self::SelectionBg => "Selection Bg",
            Self::SelectionFg => "Selection Fg",
            Self::Ansi(0) => "ANSI 0 · Black",
            Self::Ansi(1) => "ANSI 1 · Red",
            Self::Ansi(2) => "ANSI 2 · Green",
            Self::Ansi(3) => "ANSI 3 · Yellow",
            Self::Ansi(4) => "ANSI 4 · Blue",
            Self::Ansi(5) => "ANSI 5 · Magenta",
            Self::Ansi(6) => "ANSI 6 · Cyan",
            Self::Ansi(7) => "ANSI 7 · White",
            Self::Ansi(8) => "ANSI 8 · Br.Black",
            Self::Ansi(9) => "ANSI 9 · Br.Red",
            Self::Ansi(10) => "ANSI 10 · Br.Green",
            Self::Ansi(11) => "ANSI 11 · Br.Yellow",
            Self::Ansi(12) => "ANSI 12 · Br.Blue",
            Self::Ansi(13) => "ANSI 13 · Br.Magenta",
            Self::Ansi(14) => "ANSI 14 · Br.Cyan",
            Self::Ansi(15) => "ANSI 15 · Br.White",
            Self::Ansi(_) => "ANSI Color",
        }
    }

    /// Reads this color slot's current [`RgbColor`] from a [`ThemePalette`].
    pub fn read_from(self, theme: &ThemePalette) -> RgbColor {
        let c = &theme.colors;
        match self {
            Self::Bg => c.bg,
            Self::Surface => c.surface,
            Self::Elevated => c.elevated,
            Self::Border => c.border,
            Self::Text => c.text,
            Self::TextMuted => c.text_muted,
            Self::Accent => c.accent,
            Self::Success => c.success,
            Self::Warning => c.warning,
            Self::Danger => c.danger,
            Self::TermBg => c.term_bg,
            Self::TermFg => c.term_fg,
            Self::Cursor => c.cursor,
            Self::CursorText => c.cursor_text,
            Self::SelectionBg => c.selection_bg,
            Self::SelectionFg => c.selection_fg,
            Self::Ansi(idx) => theme.ansi.get(idx).unwrap_or(RgbColor::BLACK),
        }
    }

    /// Writes a new [`RgbColor`] into this slot on a mutable [`ThemePalette`].
    pub fn apply_to(self, theme: &mut ThemePalette, color: RgbColor) {
        let c = &mut theme.colors;
        match self {
            Self::Bg => c.bg = color,
            Self::Surface => c.surface = color,
            Self::Elevated => c.elevated = color,
            Self::Border => c.border = color,
            Self::Text => c.text = color,
            Self::TextMuted => c.text_muted = color,
            Self::Accent => c.accent = color,
            Self::Success => c.success = color,
            Self::Warning => c.warning = color,
            Self::Danger => c.danger = color,
            Self::TermBg => c.term_bg = color,
            Self::TermFg => c.term_fg = color,
            Self::Cursor => c.cursor = color,
            Self::CursorText => c.cursor_text = color,
            Self::SelectionBg => c.selection_bg = color,
            Self::SelectionFg => c.selection_fg = color,
            Self::Ansi(idx) => {
                theme.ansi.set(idx, color);
            }
        }
    }

    /// Returns a paired background color for displaying a WCAG contrast badge when relevant.
    pub fn contrast_background(self, theme: &ThemePalette) -> Option<RgbColor> {
        match self {
            Self::Text
            | Self::TextMuted
            | Self::Accent
            | Self::Success
            | Self::Warning
            | Self::Danger => Some(theme.colors.surface),
            Self::TermFg | Self::Ansi(_) => Some(theme.colors.term_bg),
            Self::SelectionFg => Some(theme.colors.selection_bg),
            Self::CursorText => Some(theme.colors.cursor),
            _ => None,
        }
    }
}

/// Shared state synchronized between [`crate::ThemesPlugin`] and [`crate::ThemesUiPlugin`].
///
/// The registry starts **empty** (`ThemeRegistry::empty()`) so disabled startup incurs zero
/// disk reads; built-ins and `themes/*.toml` are loaded lazily in [`Self::activate_with`] and
/// cleared in [`Self::deactivate`].
#[derive(Clone, Debug)]
pub struct ThemesSharedState {
    pub themes_dir: PathBuf,
    pub active: bool,
    pub active_theme_id: String,
    pub registry: ThemeRegistry,
    pub cli_theme_override: Option<String>,
}

impl ThemesSharedState {
    pub fn new(themes_dir: PathBuf) -> Self {
        Self {
            themes_dir,
            active: false,
            active_theme_id: DEFAULT_THEME_ID.to_string(),
            registry: ThemeRegistry::empty(),
            cli_theme_override: None,
        }
    }

    /// Lazily loads built-ins and custom `themes/*.toml` from disk on plugin activation.
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>, config_root: Option<&Path>) {
        if self.themes_dir.as_os_str().is_empty()
            && let Some(root) = config_root
        {
            self.themes_dir = root.join("themes");
        }

        let cfg = ThemesConfig::from_toml(raw_config);
        self.registry = match ThemeRegistry::load_from_dir(&self.themes_dir) {
            Ok(reg) => reg,
            Err(err) => {
                tracing::warn!(
                    ?err,
                    dir = %self.themes_dir.display(),
                    "failed to load custom themes from disk; falling back to built-in catalog"
                );
                ThemeRegistry::with_builtins()
            }
        };

        let target_id = self
            .cli_theme_override
            .as_deref()
            .unwrap_or(&cfg.active_theme);
        if let Some(found) = self.registry.find_flexible(target_id) {
            self.active_theme_id = found.id.clone();
        } else {
            self.active_theme_id = DEFAULT_THEME_ID.to_string();
        }
        self.active = true;
    }

    /// Clears all loaded themes from memory on plugin deactivation.
    pub fn deactivate(&mut self) {
        self.active = false;
        self.registry.clear();
    }

    /// Returns the active [`ThemePalette`] when active, or `None` when disabled.
    pub fn active_palette(&self) -> Option<ThemePalette> {
        self.active
            .then(|| self.registry.get_or_default(&self.active_theme_id))
    }

    /// Applies `--theme <id>` CLI override. Returns `true` if recognized.
    pub fn apply_cli_flag(&mut self, flag: &str, value: Option<&str>) -> bool {
        if flag != "--theme" {
            return false;
        }
        let Some(raw) = value.map(str::trim).filter(|s| !s.is_empty()) else {
            return false;
        };
        self.cli_theme_override = Some(raw.to_string());
        if self.active
            && let Some(found) = self.registry.find_flexible(raw)
        {
            self.active_theme_id = found.id.clone();
            return true;
        }
        true
    }

    /// Selects an existing theme by ID (or flexible name/slug match).
    pub fn select_theme(&mut self, id: &str) -> Option<ThemePalette> {
        let found = self.registry.find_flexible(id)?.clone();
        self.active_theme_id = found.id.clone();
        Some(found)
    }

    /// Steps through the ordered theme catalog by `delta` (`+1` next, `-1` previous).
    pub fn step_theme(&mut self, delta: isize) -> Option<ThemePalette> {
        let ordered: Vec<String> = self
            .registry
            .list()
            .into_iter()
            .map(|t| t.id.clone())
            .collect();
        if ordered.is_empty() {
            return None;
        }
        let cur = ordered
            .iter()
            .position(|id| id == &self.active_theme_id)
            .unwrap_or(0);
        let len = ordered.len() as isize;
        let next_idx = (cur as isize + delta).rem_euclid(len) as usize;
        let next_id = &ordered[next_idx];
        self.active_theme_id = next_id.clone();
        self.registry.get(next_id).cloned()
    }

    /// Synchronizes custom themes and modified built-ins to `<themes_dir>/*.toml`.
    pub fn persist_registry(&self) {
        if self.themes_dir.as_os_str().is_empty() {
            return;
        }
        if let Err(err) = self.registry.sync_to_dir(&self.themes_dir) {
            tracing::warn!(
                ?err,
                dir = %self.themes_dir.display(),
                "failed to persist custom themes to disk"
            );
        }
    }

    /// Serializes `[plugins.settings."pawsh.themes"]` config value.
    pub fn config_toml(&self) -> toml::Value {
        ThemesConfig {
            active_theme: self.active_theme_id.clone(),
        }
        .to_toml()
    }
}

/// Outcome of handling keyboard or paste input inside the inline Hex color field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HexInputOutcome {
    /// Keystroke was not consumed (e.g. control/platform shortcut like Cmd+V).
    Ignored,
    /// Keystroke updated the local text buffer or focus state without committing a new color yet.
    UpdatedUi,
    /// Keystroke produced a valid color to apply live to `slot`.
    ApplyColor { slot: ColorSlotId, color: RgbColor },
}

/// Transient GPUI UI state owned by [`crate::ThemesUiPlugin`].
#[derive(Clone, Debug)]
pub struct ThemesUiState {
    pub theme_filter: ThemeFilter,
    pub selected_slot: ColorSlotId,
    pub slider_mode: ColorSliderMode,
    pub hex_focused: bool,
    pub hex_input: String,
    pub hex_invalid: bool,
    pub original_slot_color: Option<RgbColor>,
    pub cached_hsl: HslColor,
    /// Optional status feedback message `(text, is_error)`.
    pub toast_message: Option<(String, bool)>,
}

impl Default for ThemesUiState {
    fn default() -> Self {
        let default_color = RgbColor::from_u32(0x60A5FA);
        Self {
            theme_filter: ThemeFilter::All,
            selected_slot: ColorSlotId::Accent,
            slider_mode: ColorSliderMode::Rgb,
            hex_focused: false,
            hex_input: default_color.to_hex(),
            hex_invalid: false,
            original_slot_color: Some(default_color),
            cached_hsl: rgb_to_hsl(default_color),
            toast_message: None,
        }
    }
}

impl ThemesUiState {
    /// Synchronizes `hex_input`, `cached_hsl`, and optional `original_slot_color` with `palette`.
    pub fn sync_selected_slot(&mut self, palette: &ThemePalette, reset_original: bool) {
        let color = self.selected_slot.read_from(palette);
        self.hex_input = color.to_hex();
        self.hex_invalid = false;
        self.cached_hsl = rgb_to_hsl(color);
        if reset_original || self.original_slot_color.is_none() {
            self.original_slot_color = Some(color);
        }
    }

    pub fn set_toast(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast_message = Some((message.into(), is_error));
    }

    pub fn clear_toast(&mut self) {
        self.toast_message = None;
    }

    /// Updates `hex_input` and `cached_hsl` after a live slider or swatch color edit.
    pub fn record_color_applied(&mut self, slot: ColorSlotId, color: RgbColor) {
        if slot == self.selected_slot {
            self.hex_input = color.to_hex();
            self.hex_invalid = false;
            if hsl_to_rgb(self.cached_hsl) != color {
                self.cached_hsl = rgb_to_hsl(color);
            }
        }
    }

    /// Handles keyboard typing inside the focused Hex color input.
    pub fn handle_hex_key(&mut self, keystroke: &Keystroke) -> HexInputOutcome {
        let key = keystroke.key.as_str();
        match key {
            "escape" => {
                self.hex_focused = false;
                return HexInputOutcome::UpdatedUi;
            }
            "enter" => {
                if let Some(color) = parse_hex_lenient(&self.hex_input) {
                    self.hex_input = color.to_hex();
                    self.hex_invalid = false;
                    self.cached_hsl = rgb_to_hsl(color);
                    self.hex_focused = false;
                    return HexInputOutcome::ApplyColor {
                        slot: self.selected_slot,
                        color,
                    };
                }
                self.hex_invalid = true;
                return HexInputOutcome::UpdatedUi;
            }
            "backspace" => {
                self.hex_input.pop();
                if self.hex_input.is_empty() {
                    self.hex_input.push('#');
                }
            }
            _ => {
                if keystroke.modifiers.control || keystroke.modifiers.platform {
                    return HexInputOutcome::Ignored;
                }
                if let Some(text) = keystroke.key_char.as_deref() {
                    for ch in text.chars() {
                        if ch == '#' && self.hex_input.is_empty() {
                            self.hex_input.push('#');
                        } else if ch.is_ascii_hexdigit() {
                            if !self.hex_input.starts_with('#') {
                                self.hex_input.insert(0, '#');
                            }
                            if self.hex_input.len() < 7 {
                                self.hex_input.push(ch.to_ascii_uppercase());
                            }
                        }
                    }
                }
            }
        }

        // Apply immediately on valid 6-digit hex (#RRGGBB) for 0ms live preview!
        if self.hex_input.len() == 7
            && let Some(color) = parse_hex_lenient(&self.hex_input)
        {
            self.hex_invalid = false;
            self.cached_hsl = rgb_to_hsl(color);
            return HexInputOutcome::ApplyColor {
                slot: self.selected_slot,
                color,
            };
        }
        self.hex_invalid =
            self.hex_input.len() > 1 && parse_hex_lenient(&self.hex_input).is_none();
        HexInputOutcome::UpdatedUi
    }

    /// Handles pasting a hex string directly into the focused Hex color input.
    pub fn handle_hex_paste(&mut self, text: &str) -> HexInputOutcome {
        if let Some(color) = parse_hex_lenient(text) {
            self.hex_input = color.to_hex();
            self.hex_invalid = false;
            self.cached_hsl = rgb_to_hsl(color);
            return HexInputOutcome::ApplyColor {
                slot: self.selected_slot,
                color,
            };
        }
        let cleaned: String = text
            .trim()
            .chars()
            .filter(|c| *c == '#' || c.is_ascii_hexdigit())
            .take(7)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        self.hex_input = if cleaned.is_empty() {
            "#".to_string()
        } else if cleaned.starts_with('#') {
            cleaned
        } else {
            format!("#{cleaned}")
        };
        self.hex_invalid = true;
        HexInputOutcome::UpdatedUi
    }
}

/// Plugin-private UI messages dispatched via [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq)]
pub enum ThemesMessage {
    SetThemeFilter(ThemeFilter),
    SelectTheme(String),
    DuplicateTheme(String),
    ResetTheme(String),
    ExportActiveThemeToml,
    ExportActiveThemeJson,
    ImportThemeFromClipboard,
    SelectColorSlot(ColorSlotId),
    SetColorSliderMode(ColorSliderMode),
    SetHexFocus(bool),
    SetThemeColor { slot: ColorSlotId, color: RgbColor },
    ClearToast,
    OpenColorsTab,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::pawsh_obsidian;
    use gpui::Modifiers;

    #[test]
    fn color_slot_roundtrip_all_32_slots() {
        let mut theme = pawsh_obsidian();
        let test_rgb = RgbColor::new(0x12, 0x34, 0x56);

        let all_slots: Vec<ColorSlotId> = ColorSlotId::UI_CHROME
            .into_iter()
            .chain(ColorSlotId::TERMINAL_CORE)
            .chain(ColorSlotId::ANSI_NORMAL)
            .chain(ColorSlotId::ANSI_BRIGHT)
            .collect();
        assert_eq!(all_slots.len(), 32);

        for slot in all_slots {
            slot.apply_to(&mut theme, test_rgb);
            assert_eq!(slot.read_from(&theme), test_rgb, "slot {:?} failed", slot);
        }
    }

    #[test]
    fn hex_key_typing_and_paste_emit_live_color_edits() {
        let mut ui = ThemesUiState {
            selected_slot: ColorSlotId::Accent,
            hex_focused: true,
            hex_input: "#".to_string(),
            ..Default::default()
        };

        let mut last = HexInputOutcome::Ignored;
        for ch in ['F', 'F', '8', '8', '0', '0'] {
            let ks = Keystroke {
                modifiers: Modifiers::default(),
                key: ch.to_ascii_lowercase().to_string(),
                key_char: Some(ch.to_string()),
            };
            last = ui.handle_hex_key(&ks);
        }

        assert_eq!(
            last,
            HexInputOutcome::ApplyColor {
                slot: ColorSlotId::Accent,
                color: RgbColor::from_u32(0xFF8800),
            }
        );
        assert!(!ui.hex_invalid);

        // Paste shorthand hex commits immediately.
        assert_eq!(
            ui.handle_hex_paste(" #0f8 "),
            HexInputOutcome::ApplyColor {
                slot: ColorSlotId::Accent,
                color: RgbColor::new(0x00, 0xFF, 0x88),
            }
        );
        assert_eq!(ui.hex_input, "#00FF88");
        assert!(!ui.hex_invalid);
    }
}
