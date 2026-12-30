//! Shared domain state, persisted config, 32-slot color identifiers, transient UI editor state,
//! and plugin-private UI messages for `pawsh.themes`.

use crate::color_math::{HslColor, hsl_to_rgb, parse_hex_lenient, rgb_to_hsl};
use crate::importers::{ContrastWarningKind, ThemeImportFormat, ThemeImportReport};
use crate::registry::ThemeRegistry;
use gpui_kit::{App, Keystroke};
use pawsh_core::{RgbColor, SystemHighContrast, ThemePalette, ThemeTone};
use pawsh_ui::{TextEditOutcome, TextEditState};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Default built-in theme identifier when none is persisted.
pub const DEFAULT_THEME_ID: &str = "pawsh-obsidian";

/// Default dark theme used when Follow-System mode is enabled.
pub const DEFAULT_DARK_THEME_ID: &str = "pawsh-obsidian";

/// Default light theme used when Follow-System mode is enabled.
pub const DEFAULT_LIGHT_THEME_ID: &str = "pawsh-porcelain";

/// Default dark high-contrast theme used when OS High Contrast is active.
pub const DEFAULT_HC_DARK_THEME_ID: &str = "pawsh-hc-dark";

/// Default light high-contrast theme used when OS High Contrast Light is active.
pub const DEFAULT_HC_LIGHT_THEME_ID: &str = "pawsh-hc-light";

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.themes"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ThemesConfig {
    pub active_theme: String,
    #[serde(default)]
    pub follow_system: bool,
    #[serde(default)]
    pub use_system_accent: bool,
    #[serde(default = "default_light_theme_id")]
    pub light_theme_id: String,
    #[serde(default = "default_dark_theme_id")]
    pub dark_theme_id: String,
    #[serde(default = "default_auto_high_contrast")]
    pub auto_high_contrast: bool,
    #[serde(default = "default_hc_dark_theme_id")]
    pub high_contrast_dark_theme_id: String,
    #[serde(default = "default_hc_light_theme_id")]
    pub high_contrast_light_theme_id: String,
}

fn default_light_theme_id() -> String {
    DEFAULT_LIGHT_THEME_ID.to_string()
}

fn default_dark_theme_id() -> String {
    DEFAULT_DARK_THEME_ID.to_string()
}

const fn default_auto_high_contrast() -> bool {
    true
}

fn default_hc_dark_theme_id() -> String {
    DEFAULT_HC_DARK_THEME_ID.to_string()
}

fn default_hc_light_theme_id() -> String {
    DEFAULT_HC_LIGHT_THEME_ID.to_string()
}

impl Default for ThemesConfig {
    fn default() -> Self {
        Self {
            active_theme: DEFAULT_THEME_ID.to_string(),
            follow_system: false,
            use_system_accent: false,
            light_theme_id: default_light_theme_id(),
            dark_theme_id: default_dark_theme_id(),
            auto_high_contrast: default_auto_high_contrast(),
            high_contrast_dark_theme_id: default_hc_dark_theme_id(),
            high_contrast_light_theme_id: default_hc_light_theme_id(),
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
                if cfg.light_theme_id.trim().is_empty() {
                    cfg.light_theme_id = default_light_theme_id();
                }
                if cfg.dark_theme_id.trim().is_empty() {
                    cfg.dark_theme_id = default_dark_theme_id();
                }
                if cfg.high_contrast_dark_theme_id.trim().is_empty() {
                    cfg.high_contrast_dark_theme_id = default_hc_dark_theme_id();
                }
                if cfg.high_contrast_light_theme_id.trim().is_empty() {
                    cfg.high_contrast_light_theme_id = default_hc_light_theme_id();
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
    HighContrast,
    Custom,
}

impl ThemeFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Dark,
        Self::Light,
        Self::HighContrast,
        Self::Custom,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::HighContrast => "Contrast",
            Self::Custom => "Custom",
        }
    }

    pub const fn key(self) -> crate::i18n::ThemesKey {
        match self {
            Self::All => crate::i18n::ThemesKey::FilterAll,
            Self::Dark => crate::i18n::ThemesKey::FilterDark,
            Self::Light => crate::i18n::ThemesKey::FilterLight,
            Self::HighContrast => crate::i18n::ThemesKey::FilterHighContrast,
            Self::Custom => crate::i18n::ThemesKey::FilterCustom,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub fn matches(self, theme: &ThemePalette) -> bool {
        match self {
            Self::All => true,
            Self::Dark => !theme.is_light,
            Self::Light => theme.is_light,
            Self::HighContrast => theme.high_contrast,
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

    /// Stable numeric index (`0..32`) for zero-alloc GPUI tuple [`gpui_kit::ElementId`]s.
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

    /// Typed translation key for this color slot under the `themes` namespace.
    pub const fn key(self) -> crate::i18n::ThemesKey {
        use crate::i18n::ThemesKey;
        match self {
            Self::Bg => ThemesKey::SlotBg,
            Self::Surface => ThemesKey::SlotSurface,
            Self::Elevated => ThemesKey::SlotElevated,
            Self::Border => ThemesKey::SlotBorder,
            Self::Text => ThemesKey::SlotText,
            Self::TextMuted => ThemesKey::SlotTextMuted,
            Self::Accent => ThemesKey::SlotAccent,
            Self::Success => ThemesKey::SlotSuccess,
            Self::Warning => ThemesKey::SlotWarning,
            Self::Danger => ThemesKey::SlotDanger,
            Self::TermBg => ThemesKey::SlotTermBg,
            Self::TermFg => ThemesKey::SlotTermFg,
            Self::Cursor => ThemesKey::SlotCursor,
            Self::CursorText => ThemesKey::SlotCursorText,
            Self::SelectionBg => ThemesKey::SlotSelectionBg,
            Self::SelectionFg => ThemesKey::SlotSelectionFg,
            // ANSI 0 and any out-of-range index fall through to `Self::Ansi(_)`.
            Self::Ansi(1) => ThemesKey::SlotAnsi1,
            Self::Ansi(2) => ThemesKey::SlotAnsi2,
            Self::Ansi(3) => ThemesKey::SlotAnsi3,
            Self::Ansi(4) => ThemesKey::SlotAnsi4,
            Self::Ansi(5) => ThemesKey::SlotAnsi5,
            Self::Ansi(6) => ThemesKey::SlotAnsi6,
            Self::Ansi(7) => ThemesKey::SlotAnsi7,
            Self::Ansi(8) => ThemesKey::SlotAnsi8,
            Self::Ansi(9) => ThemesKey::SlotAnsi9,
            Self::Ansi(10) => ThemesKey::SlotAnsi10,
            Self::Ansi(11) => ThemesKey::SlotAnsi11,
            Self::Ansi(12) => ThemesKey::SlotAnsi12,
            Self::Ansi(13) => ThemesKey::SlotAnsi13,
            Self::Ansi(14) => ThemesKey::SlotAnsi14,
            Self::Ansi(15) => ThemesKey::SlotAnsi15,
            Self::Ansi(_) => ThemesKey::SlotAnsi0,
        }
    }

    /// Translation key for this color slot under the `themes` namespace.
    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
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
    pub follow_system: bool,
    pub use_system_accent: bool,
    pub light_theme_id: String,
    pub dark_theme_id: String,
    pub auto_high_contrast: bool,
    pub high_contrast_dark_theme_id: String,
    pub high_contrast_light_theme_id: String,
    pub system_tone: ThemeTone,
    pub system_accent: Option<RgbColor>,
    pub system_high_contrast: SystemHighContrast,
    pub registry: ThemeRegistry,
    pub cli_theme_override: Option<String>,
}

impl ThemesSharedState {
    pub fn new(themes_dir: PathBuf) -> Self {
        Self {
            themes_dir,
            active: false,
            active_theme_id: DEFAULT_THEME_ID.to_string(),
            follow_system: false,
            use_system_accent: false,
            light_theme_id: DEFAULT_LIGHT_THEME_ID.to_string(),
            dark_theme_id: DEFAULT_DARK_THEME_ID.to_string(),
            auto_high_contrast: true,
            high_contrast_dark_theme_id: DEFAULT_HC_DARK_THEME_ID.to_string(),
            high_contrast_light_theme_id: DEFAULT_HC_LIGHT_THEME_ID.to_string(),
            system_tone: ThemeTone::Dark,
            system_accent: None,
            system_high_contrast: SystemHighContrast::inactive(),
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

        self.follow_system = cfg.follow_system;
        self.use_system_accent = cfg.use_system_accent;
        self.light_theme_id = self
            .registry
            .find_flexible(&cfg.light_theme_id)
            .map_or_else(|| DEFAULT_LIGHT_THEME_ID.to_string(), |t| t.id.clone());
        self.dark_theme_id = self
            .registry
            .find_flexible(&cfg.dark_theme_id)
            .map_or_else(|| DEFAULT_DARK_THEME_ID.to_string(), |t| t.id.clone());
        self.auto_high_contrast = cfg.auto_high_contrast;
        self.high_contrast_dark_theme_id = self
            .registry
            .find_flexible(&cfg.high_contrast_dark_theme_id)
            .map_or_else(|| DEFAULT_HC_DARK_THEME_ID.to_string(), |t| t.id.clone());
        self.high_contrast_light_theme_id = self
            .registry
            .find_flexible(&cfg.high_contrast_light_theme_id)
            .map_or_else(|| DEFAULT_HC_LIGHT_THEME_ID.to_string(), |t| t.id.clone());

        let target_id = self
            .cli_theme_override
            .as_deref()
            .unwrap_or(&cfg.active_theme);
        if let Some(found) = self.registry.find_flexible(target_id) {
            self.active_theme_id.clone_from(&found.id);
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

    /// Resolves the effective theme identifier for `(tone, high_contrast)`, honoring
    /// `--theme` CLI overrides first, OS High Contrast second (when `auto_high_contrast`
    /// is enabled), and `follow_system` light/dark pairs third.
    pub fn effective_theme_id_for_system(
        &self,
        tone: ThemeTone,
        high_contrast: SystemHighContrast,
    ) -> &str {
        if self.cli_theme_override.is_some() {
            return &self.active_theme_id;
        }
        if self.auto_high_contrast && high_contrast.active {
            return match high_contrast.effective_tone(tone) {
                ThemeTone::Light => &self.high_contrast_light_theme_id,
                ThemeTone::Dark => &self.high_contrast_dark_theme_id,
            };
        }
        if self.follow_system {
            match tone {
                ThemeTone::Light => &self.light_theme_id,
                ThemeTone::Dark => &self.dark_theme_id,
            }
        } else {
            &self.active_theme_id
        }
    }

    /// Resolves the effective theme identifier for `tone` using the stored `system_high_contrast`.
    pub fn effective_theme_id_for_tone(&self, tone: ThemeTone) -> &str {
        self.effective_theme_id_for_system(tone, self.system_high_contrast)
    }

    /// Resolves the effective theme identifier for the currently observed `system_tone`.
    pub fn effective_theme_id(&self) -> &str {
        self.effective_theme_id_for_system(self.system_tone, self.system_high_contrast)
    }

    /// Returns the resolved [`ThemePalette`] for `(system_tone, system_accent, system_high_contrast)`
    /// when active, or `None` when disabled.
    pub fn active_palette_for_system(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
        system_high_contrast: SystemHighContrast,
    ) -> Option<ThemePalette> {
        if !self.active {
            return None;
        }
        let palette = self
            .registry
            .get_or_default(self.effective_theme_id_for_system(system_tone, system_high_contrast));
        if self.use_system_accent
            && !palette.high_contrast
            && let Some(accent) = system_accent.or(self.system_accent)
        {
            Some(palette.with_accent(accent))
        } else {
            Some(palette)
        }
    }

    /// Returns the resolved [`ThemePalette`] for `(system_tone, system_accent)` when active,
    /// or `None` when disabled.
    pub fn active_palette_for_appearance(
        &self,
        system_tone: ThemeTone,
        system_accent: Option<RgbColor>,
    ) -> Option<ThemePalette> {
        self.active_palette_for_system(system_tone, system_accent, self.system_high_contrast)
    }

    /// Returns the resolved [`ThemePalette`] for `tone` when active, or `None` when disabled.
    pub fn active_palette_for_tone(&self, tone: ThemeTone) -> Option<ThemePalette> {
        self.active_palette_for_appearance(tone, self.system_accent)
    }

    /// Returns the active [`ThemePalette`] when active, or `None` when disabled.
    pub fn active_palette(&self) -> Option<ThemePalette> {
        self.active_palette_for_appearance(self.system_tone, self.system_accent)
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
            self.active_theme_id.clone_from(&found.id);
            return true;
        }
        true
    }

    /// Selects an existing theme manually (clears any CLI override and turns off `follow_system`).
    pub fn select_theme(&mut self, id: &str) -> Option<ThemePalette> {
        let found = self.registry.find_flexible(id)?.clone();
        self.cli_theme_override = None;
        self.follow_system = false;
        if self.auto_high_contrast && self.system_high_contrast.active {
            let hc_tone = self.system_high_contrast.effective_tone(self.system_tone);
            if found.high_contrast && found.tone() == hc_tone {
                match hc_tone {
                    ThemeTone::Light => self.high_contrast_light_theme_id.clone_from(&found.id),
                    ThemeTone::Dark => self.high_contrast_dark_theme_id.clone_from(&found.id),
                }
            } else {
                self.auto_high_contrast = false;
            }
        }
        self.active_theme_id.clone_from(&found.id);
        self.active_palette().or(Some(found))
    }

    /// Enables or disables automatic high-contrast theme switching when OS High Contrast is active.
    pub fn set_auto_high_contrast(&mut self, enabled: bool) -> Option<ThemePalette> {
        self.cli_theme_override = None;
        self.auto_high_contrast = enabled;
        self.active_palette()
    }

    /// Updates the preferred High Contrast Dark theme used when OS High Contrast Dark is active.
    pub fn set_high_contrast_dark_theme(&mut self, id: &str) -> Option<ThemePalette> {
        let found = self.registry.find_flexible(id)?.clone();
        self.high_contrast_dark_theme_id = found.id;
        self.active_palette()
    }

    /// Updates the preferred High Contrast Light theme used when OS High Contrast Light is active.
    pub fn set_high_contrast_light_theme(&mut self, id: &str) -> Option<ThemePalette> {
        let found = self.registry.find_flexible(id)?.clone();
        self.high_contrast_light_theme_id = found.id;
        self.active_palette()
    }

    /// Enables or disables Follow-System Light/Dark auto-switching.
    pub fn set_follow_system(&mut self, enabled: bool) -> Option<ThemePalette> {
        self.cli_theme_override = None;
        self.follow_system = enabled;
        self.active_palette()
    }

    /// Enables or disables overriding the active theme's accent color with the OS accent color.
    pub fn set_use_system_accent(&mut self, enabled: bool) -> Option<ThemePalette> {
        self.use_system_accent = enabled;
        self.active_palette()
    }

    /// Updates the preferred Light theme used when `follow_system` is enabled.
    pub fn set_light_theme(&mut self, id: &str) -> Option<ThemePalette> {
        let found = self.registry.find_flexible(id)?.clone();
        self.light_theme_id = found.id;
        self.active_palette()
    }

    /// Updates the preferred Dark theme used when `follow_system` is enabled.
    pub fn set_dark_theme(&mut self, id: &str) -> Option<ThemePalette> {
        let found = self.registry.find_flexible(id)?.clone();
        self.dark_theme_id = found.id;
        self.active_palette()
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
        let current_id = self.effective_theme_id().to_string();
        let cur = ordered.iter().position(|id| id == &current_id).unwrap_or(0);
        let len = ordered.len().cast_signed();
        let next_idx = (cur.cast_signed() + delta).rem_euclid(len).cast_unsigned();
        let next_id = &ordered[next_idx];
        self.cli_theme_override = None;
        self.follow_system = false;
        if self.auto_high_contrast && self.system_high_contrast.active {
            self.auto_high_contrast = false;
        }
        self.active_theme_id.clone_from(next_id);
        self.active_palette()
            .or_else(|| self.registry.get(next_id).cloned())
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
            follow_system: self.follow_system,
            use_system_accent: self.use_system_accent,
            light_theme_id: self.light_theme_id.clone(),
            dark_theme_id: self.dark_theme_id.clone(),
            auto_high_contrast: self.auto_high_contrast,
            high_contrast_dark_theme_id: self.high_contrast_dark_theme_id.clone(),
            high_contrast_light_theme_id: self.high_contrast_light_theme_id.clone(),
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

/// Summary of the most recent community or native theme import displayed in the Themes tab.
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeImportFeedback {
    pub theme_name: String,
    pub detected_format: ThemeImportFormat,
    pub terminal_contrast: f32,
    pub ui_contrast: f32,
    pub adjusted_slots_count: usize,
    pub warnings: Vec<ContrastWarningKind>,
}

impl ThemeImportFeedback {
    pub fn from_report(report: &ThemeImportReport) -> Self {
        Self {
            theme_name: report.palette.name.clone(),
            detected_format: report.detected_format,
            terminal_contrast: report.terminal_contrast,
            ui_contrast: report.ui_contrast,
            adjusted_slots_count: report.adjusted_slots.len(),
            warnings: report.warnings.clone(),
        }
    }
}

/// Transient GPUI UI state owned by [`crate::ThemesUiPlugin`].
#[derive(Clone, Debug)]
pub struct ThemesUiState {
    pub theme_filter: ThemeFilter,
    pub selected_slot: ColorSlotId,
    pub slider_mode: ColorSliderMode,
    pub hex_focused: bool,
    pub hex_input: TextEditState,
    pub hex_invalid: bool,
    pub original_slot_color: Option<RgbColor>,
    pub cached_hsl: HslColor,
    /// Selected community/native import format (`Auto` by default).
    pub import_format: ThemeImportFormat,
    /// File path input buffer for importing a theme file from disk.
    pub import_path_input: TextEditState,
    pub import_path_focused: bool,
    /// Detailed summary & WCAG contrast warnings from the latest import.
    pub last_import_feedback: Option<ThemeImportFeedback>,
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
            hex_input: TextEditState::new(default_color.to_hex()),
            hex_invalid: false,
            original_slot_color: Some(default_color),
            cached_hsl: rgb_to_hsl(default_color),
            import_format: ThemeImportFormat::Auto,
            import_path_input: TextEditState::new(String::new()),
            import_path_focused: false,
            last_import_feedback: None,
            toast_message: None,
        }
    }
}

#[inline]
fn is_hex_input_char(ch: char) -> bool {
    ch == '#' || ch.is_ascii_hexdigit()
}

impl ThemesUiState {
    /// Synchronizes `hex_input`, `cached_hsl`, and optional `original_slot_color` with `palette`.
    pub fn sync_selected_slot(&mut self, palette: &ThemePalette, reset_original: bool) {
        let color = self.selected_slot.read_from(palette);
        self.hex_input.set_text(color.to_hex());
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
            let hex = color.to_hex();
            if self.hex_input.text().eq_ignore_ascii_case(&hex) {
                self.hex_input.sync_text(&hex);
            } else {
                self.hex_input.set_text(hex);
            }
            self.hex_invalid = false;
            if hsl_to_rgb(self.cached_hsl) != color {
                self.cached_hsl = rgb_to_hsl(color);
            }
        }
    }

    /// Normalizes the hex edit buffer in place (leading `#`, uppercase hex digits, max 7 bytes)
    /// while preserving caret and selection offsets, then evaluates whether a live color applies.
    fn normalize_and_evaluate_hex(&mut self) -> HexInputOutcome {
        let raw = self.hex_input.text().to_string();
        let old_cursor = self.hex_input.cursor();
        let old_anchor = self.hex_input.selection_anchor();

        let mut normalized = String::with_capacity(7);
        let mut new_cursor = 0usize;
        let mut new_anchor = old_anchor.map(|_| 0usize);
        let mut seen_hash = false;

        // Prepend `#` if the user entered digits without a leading `#`.
        let needs_leading_hash = !raw.is_empty() && !raw.starts_with('#');
        if needs_leading_hash {
            normalized.push('#');
            seen_hash = true;
            new_cursor = 1;
            if let Some(ref mut a) = new_anchor {
                *a = 1;
            }
        }

        for (byte_idx, ch) in raw.char_indices() {
            if normalized.len() >= 7 {
                break;
            }
            let keep = if ch == '#' && !seen_hash && normalized.is_empty() {
                seen_hash = true;
                Some('#')
            } else if ch.is_ascii_hexdigit() {
                Some(ch.to_ascii_uppercase())
            } else {
                None
            };
            if let Some(out_ch) = keep {
                normalized.push(out_ch);
                let next_src = byte_idx + ch.len_utf8();
                if next_src <= old_cursor {
                    new_cursor = normalized.len();
                }
                if let (Some(oa), Some(na)) = (old_anchor, new_anchor.as_mut())
                    && next_src <= oa
                {
                    *na = normalized.len();
                }
            }
        }

        if normalized != raw {
            self.hex_input.set_text(normalized);
            self.hex_input.set_selection(new_anchor, new_cursor);
        }

        let current = self.hex_input.text();
        if current.len() == 7
            && let Some(color) = parse_hex_lenient(current)
        {
            self.hex_invalid = false;
            self.cached_hsl = rgb_to_hsl(color);
            return HexInputOutcome::ApplyColor {
                slot: self.selected_slot,
                color,
            };
        }
        self.hex_invalid = current.len() > 1 && parse_hex_lenient(current).is_none();
        HexInputOutcome::UpdatedUi
    }

    /// Inserts typed hex characters at the caret (replacing any active selection) and applies
    /// live color updates when a full 6-digit `#RRGGBB` value is formed.
    pub fn handle_hex_text_input(&mut self, text: &str) -> HexInputOutcome {
        let existing_digits = self
            .hex_input
            .text()
            .chars()
            .filter(char::is_ascii_hexdigit)
            .count();
        let selected_digits = self
            .hex_input
            .selected_text()
            .map_or(0, |s| s.chars().filter(char::is_ascii_hexdigit).count());
        let remaining_digits =
            6usize.saturating_sub(existing_digits.saturating_sub(selected_digits));

        let mut filtered = String::new();
        let mut added_digits = 0usize;
        let has_hash_outside_sel = self.hex_input.text().starts_with('#')
            && !self
                .hex_input
                .selection_range()
                .is_some_and(|r| r.start == 0 && r.end > 0);

        for ch in text.chars() {
            if ch == '#' && !has_hash_outside_sel && filtered.is_empty() {
                filtered.push('#');
            } else if ch.is_ascii_hexdigit() && added_digits < remaining_digits {
                filtered.push(ch.to_ascii_uppercase());
                added_digits += 1;
            }
        }

        if filtered.is_empty() {
            return HexInputOutcome::UpdatedUi;
        }
        self.hex_input.insert_str(&filtered);
        self.normalize_and_evaluate_hex()
    }

    /// Handles keyboard editing, navigation, and native clipboard shortcuts (`Ctrl/Cmd + C/V/X/A`,
    /// `Shift+Arrows`, `Home`/`End`, `Backspace`/`Delete`) inside the focused Hex color input.
    pub fn handle_hex_key_with_cx(
        &mut self,
        keystroke: &Keystroke,
        cx: &mut App,
    ) -> HexInputOutcome {
        let key = keystroke.key.as_str();
        match key {
            "escape" => {
                self.hex_focused = false;
                self.hex_input.collapse_selection();
                return HexInputOutcome::UpdatedUi;
            }
            "enter" => {
                if let Some(color) = parse_hex_lenient(self.hex_input.text()) {
                    self.hex_input.set_text(color.to_hex());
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
            _ => {}
        }

        // Route `Ctrl+V` / `Cmd+V` through smart hex paste (supports full `#RGB`/`#RRGGBB`
        // replacement as well as partial selection edits).
        let m = &keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            m.platform && !m.control && !m.alt
        } else {
            m.control && !m.platform && !m.alt
        };
        if primary && !m.shift && key == "v" {
            if let Some(clip) = cx.read_from_clipboard().and_then(|item| item.text()) {
                return self.handle_hex_paste(&clip);
            }
            return HexInputOutcome::UpdatedUi;
        }

        match self
            .hex_input
            .handle_keystroke_with_filter(keystroke, cx, false, is_hex_input_char)
        {
            TextEditOutcome::TextChanged => return self.normalize_and_evaluate_hex(),
            TextEditOutcome::SelectionChanged => return HexInputOutcome::UpdatedUi,
            TextEditOutcome::Ignored => {}
        }

        if m.control || m.platform || m.alt {
            return HexInputOutcome::Ignored;
        }
        if let Some(text) = keystroke.key_char.as_deref() {
            return self.handle_hex_text_input(text);
        }
        HexInputOutcome::Ignored
    }

    /// Handles non-clipboard keyboard typing inside the focused Hex color input (unit-test helper).
    pub fn handle_hex_key(&mut self, keystroke: &Keystroke) -> HexInputOutcome {
        let key = keystroke.key.as_str();
        let m = &keystroke.modifiers;
        match key {
            "escape" => {
                self.hex_focused = false;
                self.hex_input.collapse_selection();
                return HexInputOutcome::UpdatedUi;
            }
            "enter" => {
                if let Some(color) = parse_hex_lenient(self.hex_input.text()) {
                    self.hex_input.set_text(color.to_hex());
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
                self.hex_input.backspace();
                return self.normalize_and_evaluate_hex();
            }
            "delete" => {
                self.hex_input.delete();
                return self.normalize_and_evaluate_hex();
            }
            "left" => {
                self.hex_input.move_left(m.shift, m.control);
                return HexInputOutcome::UpdatedUi;
            }
            "right" => {
                self.hex_input.move_right(m.shift, m.control);
                return HexInputOutcome::UpdatedUi;
            }
            "home" => {
                self.hex_input.move_home(m.shift);
                return HexInputOutcome::UpdatedUi;
            }
            "end" => {
                self.hex_input.move_end(m.shift);
                return HexInputOutcome::UpdatedUi;
            }
            _ => {
                if m.control || m.platform || m.alt {
                    return HexInputOutcome::Ignored;
                }
                if let Some(text) = keystroke.key_char.as_deref() {
                    return self.handle_hex_text_input(text);
                }
            }
        }
        HexInputOutcome::Ignored
    }

    /// Handles pasting a hex string (either a full `#RGB`/`#RRGGBB` color or a partial fragment
    /// replacing the active selection) into the focused Hex color input.
    pub fn handle_hex_paste(&mut self, text: &str) -> HexInputOutcome {
        let trimmed = text.trim();
        let has_partial_selection = self.hex_input.selection_range().is_some_and(|r| {
            let len = self.hex_input.len();
            r.end - r.start < len
        });

        // If the user has a partial selection (e.g. selected `A5` in `#60A5FA`), insert into that
        // selection unless they explicitly pasted a full `#`-prefixed color.
        if has_partial_selection && !trimmed.starts_with('#') {
            return self.handle_hex_text_input(trimmed);
        }

        if let Some(color) = parse_hex_lenient(trimmed) {
            self.hex_input.set_text(color.to_hex());
            self.hex_invalid = false;
            self.cached_hsl = rgb_to_hsl(color);
            return HexInputOutcome::ApplyColor {
                slot: self.selected_slot,
                color,
            };
        }

        // Partial paste into an incomplete buffer (e.g. `#60` + `A5FA`) appends at caret.
        if self.hex_input.len() < 7 {
            let outcome = self.handle_hex_text_input(trimmed);
            if matches!(outcome, HexInputOutcome::ApplyColor { .. }) {
                return outcome;
            }
            self.hex_invalid =
                self.hex_input.len() > 1 && parse_hex_lenient(self.hex_input.text()).is_none();
            return outcome;
        }

        let cleaned: String = trimmed
            .chars()
            .filter(|c| *c == '#' || c.is_ascii_hexdigit())
            .take(7)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        let next = if cleaned.is_empty() {
            "#".to_string()
        } else if cleaned.starts_with('#') {
            cleaned
        } else {
            format!("#{cleaned}")
        };
        self.hex_input.set_text(next);
        self.hex_invalid = true;
        HexInputOutcome::UpdatedUi
    }
}

/// Plugin-private UI messages dispatched via [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThemesMessage {
    SetThemeFilter(ThemeFilter),
    SelectTheme(String),
    SetFollowSystem(bool),
    SetUseSystemAccent(bool),
    SetLightTheme(String),
    SetDarkTheme(String),
    SetAutoHighContrast(bool),
    SetHighContrastDarkTheme(String),
    SetHighContrastLightTheme(String),
    DuplicateTheme(String),
    ResetTheme(String),
    ExportActiveThemeToml,
    ExportActiveThemeJson,
    ImportThemeFromClipboard,
    SetImportFormat(ThemeImportFormat),
    ImportThemeFromFileInput,
    ImportThemeFilePath(PathBuf),
    SetImportPathFocus(bool),
    SetImportPath(String),
    SetImportPathSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearImportPath,
    ClearImportFeedback,
    SelectColorSlot(ColorSlotId),
    SetColorSliderMode(ColorSliderMode),
    SetHexFocus(bool),
    SetHexSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    SetThemeColor {
        slot: ColorSlotId,
        color: RgbColor,
    },
    ClearToast,
    OpenColorsTab,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::builtins::pawsh_obsidian;
    use gpui_kit::Modifiers;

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
            assert_eq!(slot.read_from(&theme), test_rgb, "slot {slot:?} failed");
        }
    }

    #[test]
    fn hex_key_typing_and_paste_emit_live_color_edits() {
        let mut ui = ThemesUiState {
            selected_slot: ColorSlotId::Accent,
            hex_focused: true,
            hex_input: TextEditState::new("#"),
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

        // Partial selection replacement via text input (`88` -> `AA`).
        ui.hex_input.set_selection(Some(3), 5);
        assert_eq!(
            ui.handle_hex_text_input("aa"),
            HexInputOutcome::ApplyColor {
                slot: ColorSlotId::Accent,
                color: RgbColor::from_u32(0xFFAA00),
            }
        );
        assert_eq!(ui.hex_input.text(), "#FFAA00");

        // Paste shorthand hex commits immediately.
        assert_eq!(
            ui.handle_hex_paste(" #0f8 "),
            HexInputOutcome::ApplyColor {
                slot: ColorSlotId::Accent,
                color: RgbColor::new(0x00, 0xFF, 0x88),
            }
        );
        assert_eq!(ui.hex_input.text(), "#00FF88");
        assert!(!ui.hex_invalid);
    }
}
