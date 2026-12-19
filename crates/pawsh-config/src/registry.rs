use crate::model::{AnsiPalette, Theme, ThemeColors, slugify_theme_id};
use pawsh_core::RgbColor;
use std::collections::BTreeMap;
use thiserror::Error;

/// Canonical ordering of Pawsh's 8 curated built-in themes (`docs/design-spec.md` §4).
pub const BUILTIN_THEME_IDS: [&str; 8] = [
    "pawsh-obsidian",
    "tokyo-night",
    "catppuccin-mocha",
    "catppuccin-latte",
    "dracula",
    "nord",
    "rose-pine",
    "gruvbox-dark",
];

/// Errors returned during theme lookup, validation, serialization, or import.
#[derive(Debug, Error)]
pub enum ThemeError {
    #[error("theme '{0}' not found")]
    NotFound(String),
    #[error("invalid theme definition: {0}")]
    Validation(String),
    #[error("failed to serialize theme as TOML: {0}")]
    TomlSerialize(#[from] toml::ser::Error),
    #[error("failed to parse TOML theme: {0}")]
    TomlDeserialize(#[from] toml::de::Error),
    #[error("failed to parse/serialize JSON theme: {0}")]
    Json(#[from] serde_json::Error),
}

impl Theme {
    /// Built-in `Tokyo Night` theme matching `docs/design-spec.md` §4.2 verbatim.
    pub fn tokyo_night() -> Self {
        Self {
            id: "tokyo-night".to_string(),
            name: "Tokyo Night".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.84,
            default_chrome_opacity: 0.80,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x1A1B26),
                surface: RgbColor::from_u32(0x16161E),
                elevated: RgbColor::from_u32(0x24283B),
                border: RgbColor::from_u32(0x3B4261),
                text: RgbColor::from_u32(0xC0CAF5),
                text_muted: RgbColor::from_u32(0x787C99),
                accent: RgbColor::from_u32(0x7AA2F7),
                success: RgbColor::from_u32(0x9ECE6A),
                warning: RgbColor::from_u32(0xE0AF68),
                danger: RgbColor::from_u32(0xF7768E),
                term_bg: RgbColor::from_u32(0x1A1B26),
                term_fg: RgbColor::from_u32(0xC0CAF5),
                cursor: RgbColor::from_u32(0xC0CAF5),
                cursor_text: RgbColor::from_u32(0x1A1B26),
                selection_bg: RgbColor::from_u32(0x283457),
                selection_fg: RgbColor::from_u32(0xC0CAF5),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x15161E),
                red: RgbColor::from_u32(0xF7768E),
                green: RgbColor::from_u32(0x9ECE6A),
                yellow: RgbColor::from_u32(0xE0AF68),
                blue: RgbColor::from_u32(0x7AA2F7),
                magenta: RgbColor::from_u32(0xBB9AF7),
                cyan: RgbColor::from_u32(0x7DCFFF),
                white: RgbColor::from_u32(0xA9B1D6),
                bright_black: RgbColor::from_u32(0x414868),
                bright_red: RgbColor::from_u32(0xFF899D),
                bright_green: RgbColor::from_u32(0x9FE044),
                bright_yellow: RgbColor::from_u32(0xFABA4A),
                bright_blue: RgbColor::from_u32(0x8DB0FF),
                bright_magenta: RgbColor::from_u32(0xC7A9FF),
                bright_cyan: RgbColor::from_u32(0xA4DAFF),
                bright_white: RgbColor::from_u32(0xC0CAF5),
            },
        }
    }

    /// Built-in `Catppuccin Mocha` theme matching `docs/design-spec.md` §4.3 verbatim.
    pub fn catppuccin_mocha() -> Self {
        Self {
            id: "catppuccin-mocha".to_string(),
            name: "Catppuccin Mocha".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.84,
            default_chrome_opacity: 0.80,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x1E1E2E),
                surface: RgbColor::from_u32(0x181825),
                elevated: RgbColor::from_u32(0x313244),
                border: RgbColor::from_u32(0x45475A),
                text: RgbColor::from_u32(0xCDD6F4),
                text_muted: RgbColor::from_u32(0xA6ADC8),
                accent: RgbColor::from_u32(0xCBA6F7),
                success: RgbColor::from_u32(0xA6E3A1),
                warning: RgbColor::from_u32(0xF9E2AF),
                danger: RgbColor::from_u32(0xF38BA8),
                term_bg: RgbColor::from_u32(0x1E1E2E),
                term_fg: RgbColor::from_u32(0xCDD6F4),
                cursor: RgbColor::from_u32(0xF5E0DC),
                cursor_text: RgbColor::from_u32(0x1E1E2E),
                selection_bg: RgbColor::from_u32(0x45475A),
                selection_fg: RgbColor::from_u32(0xCDD6F4),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x45475A),
                red: RgbColor::from_u32(0xF38BA8),
                green: RgbColor::from_u32(0xA6E3A1),
                yellow: RgbColor::from_u32(0xF9E2AF),
                blue: RgbColor::from_u32(0x89B4FA),
                magenta: RgbColor::from_u32(0xF5C2E7),
                cyan: RgbColor::from_u32(0x94E2D5),
                white: RgbColor::from_u32(0xBAC2DE),
                bright_black: RgbColor::from_u32(0x585B70),
                bright_red: RgbColor::from_u32(0xF38BA8),
                bright_green: RgbColor::from_u32(0xA6E3A1),
                bright_yellow: RgbColor::from_u32(0xF9E2AF),
                bright_blue: RgbColor::from_u32(0x89B4FA),
                bright_magenta: RgbColor::from_u32(0xF5C2E7),
                bright_cyan: RgbColor::from_u32(0x94E2D5),
                bright_white: RgbColor::from_u32(0xCDD6F4),
            },
        }
    }

    /// Built-in `Catppuccin Latte` light acrylic theme matching `docs/design-spec.md` §4.4 verbatim.
    pub fn catppuccin_latte() -> Self {
        Self {
            id: "catppuccin-latte".to_string(),
            name: "Catppuccin Latte".to_string(),
            is_light: true,
            builtin: true,
            default_window_opacity: 0.88,
            default_chrome_opacity: 0.86,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0xEFF1F5),
                surface: RgbColor::from_u32(0xE6E9EF),
                elevated: RgbColor::from_u32(0xF7F8FB),
                border: RgbColor::from_u32(0xBCC0CC),
                text: RgbColor::from_u32(0x4C4F69),
                text_muted: RgbColor::from_u32(0x6C6F85),
                accent: RgbColor::from_u32(0x8839EF),
                success: RgbColor::from_u32(0x40A02B),
                warning: RgbColor::from_u32(0xDF8E1D),
                danger: RgbColor::from_u32(0xD20F39),
                term_bg: RgbColor::from_u32(0xEFF1F5),
                term_fg: RgbColor::from_u32(0x4C4F69),
                cursor: RgbColor::from_u32(0xDC8A78),
                cursor_text: RgbColor::from_u32(0xEFF1F5),
                selection_bg: RgbColor::from_u32(0xCCD0DA),
                selection_fg: RgbColor::from_u32(0x4C4F69),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x5C5F77),
                red: RgbColor::from_u32(0xD20F39),
                green: RgbColor::from_u32(0x40A02B),
                yellow: RgbColor::from_u32(0xDF8E1D),
                blue: RgbColor::from_u32(0x1E66F5),
                magenta: RgbColor::from_u32(0xEA76CB),
                cyan: RgbColor::from_u32(0x179299),
                white: RgbColor::from_u32(0xACB0BE),
                bright_black: RgbColor::from_u32(0x6C6F85),
                bright_red: RgbColor::from_u32(0xD20F39),
                bright_green: RgbColor::from_u32(0x40A02B),
                bright_yellow: RgbColor::from_u32(0xDF8E1D),
                bright_blue: RgbColor::from_u32(0x1E66F5),
                bright_magenta: RgbColor::from_u32(0xEA76CB),
                bright_cyan: RgbColor::from_u32(0x179299),
                bright_white: RgbColor::from_u32(0xBCC0CC),
            },
        }
    }

    /// Built-in `Dracula` theme matching `docs/design-spec.md` §4.5 verbatim.
    pub fn dracula() -> Self {
        Self {
            id: "dracula".to_string(),
            name: "Dracula".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.84,
            default_chrome_opacity: 0.80,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x282A36),
                surface: RgbColor::from_u32(0x21222C),
                elevated: RgbColor::from_u32(0x343746),
                border: RgbColor::from_u32(0x44475A),
                text: RgbColor::from_u32(0xF8F8F2),
                text_muted: RgbColor::from_u32(0x8B94B8),
                accent: RgbColor::from_u32(0xBD93F9),
                success: RgbColor::from_u32(0x50FA7B),
                warning: RgbColor::from_u32(0xFFB86C),
                danger: RgbColor::from_u32(0xFF5555),
                term_bg: RgbColor::from_u32(0x282A36),
                term_fg: RgbColor::from_u32(0xF8F8F2),
                cursor: RgbColor::from_u32(0xF8F8F2),
                cursor_text: RgbColor::from_u32(0x282A36),
                selection_bg: RgbColor::from_u32(0x44475A),
                selection_fg: RgbColor::from_u32(0xF8F8F2),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x21222C),
                red: RgbColor::from_u32(0xFF5555),
                green: RgbColor::from_u32(0x50FA7B),
                yellow: RgbColor::from_u32(0xF1FA8C),
                blue: RgbColor::from_u32(0xBD93F9),
                magenta: RgbColor::from_u32(0xFF79C6),
                cyan: RgbColor::from_u32(0x8BE9FD),
                white: RgbColor::from_u32(0xF8F8F2),
                bright_black: RgbColor::from_u32(0x6272A4),
                bright_red: RgbColor::from_u32(0xFF6E6E),
                bright_green: RgbColor::from_u32(0x69FF94),
                bright_yellow: RgbColor::from_u32(0xFFFFA5),
                bright_blue: RgbColor::from_u32(0xD6ACFF),
                bright_magenta: RgbColor::from_u32(0xFF92DF),
                bright_cyan: RgbColor::from_u32(0xA4FFFF),
                bright_white: RgbColor::from_u32(0xFFFFFF),
            },
        }
    }

    /// Built-in `Nord` theme matching `docs/design-spec.md` §4.6 verbatim.
    pub fn nord() -> Self {
        Self {
            id: "nord".to_string(),
            name: "Nord".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.84,
            default_chrome_opacity: 0.80,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x2E3440),
                surface: RgbColor::from_u32(0x272C36),
                elevated: RgbColor::from_u32(0x3B4252),
                border: RgbColor::from_u32(0x4C566A),
                text: RgbColor::from_u32(0xECEFF4),
                text_muted: RgbColor::from_u32(0x9AA5B8),
                accent: RgbColor::from_u32(0x88C0D0),
                success: RgbColor::from_u32(0xA3BE8C),
                warning: RgbColor::from_u32(0xEBCB8B),
                danger: RgbColor::from_u32(0xBF616A),
                term_bg: RgbColor::from_u32(0x2E3440),
                term_fg: RgbColor::from_u32(0xD8DEE9),
                cursor: RgbColor::from_u32(0xD8DEE9),
                cursor_text: RgbColor::from_u32(0x2E3440),
                selection_bg: RgbColor::from_u32(0x434C5E),
                selection_fg: RgbColor::from_u32(0xD8DEE9),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x3B4252),
                red: RgbColor::from_u32(0xBF616A),
                green: RgbColor::from_u32(0xA3BE8C),
                yellow: RgbColor::from_u32(0xEBCB8B),
                blue: RgbColor::from_u32(0x81A1C1),
                magenta: RgbColor::from_u32(0xB48EAD),
                cyan: RgbColor::from_u32(0x88C0D0),
                white: RgbColor::from_u32(0xE5E9F0),
                bright_black: RgbColor::from_u32(0x4C566A),
                bright_red: RgbColor::from_u32(0xBF616A),
                bright_green: RgbColor::from_u32(0xA3BE8C),
                bright_yellow: RgbColor::from_u32(0xEBCB8B),
                bright_blue: RgbColor::from_u32(0x81A1C1),
                bright_magenta: RgbColor::from_u32(0xB48EAD),
                bright_cyan: RgbColor::from_u32(0x8FBCBB),
                bright_white: RgbColor::from_u32(0xECEFF4),
            },
        }
    }

    /// Built-in `Rosé Pine` theme matching `docs/design-spec.md` §4.7 verbatim.
    pub fn rose_pine() -> Self {
        Self {
            id: "rose-pine".to_string(),
            name: "Rosé Pine".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.84,
            default_chrome_opacity: 0.80,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x191724),
                surface: RgbColor::from_u32(0x1F1D2E),
                elevated: RgbColor::from_u32(0x26233A),
                border: RgbColor::from_u32(0x403D52),
                text: RgbColor::from_u32(0xE0DEF4),
                text_muted: RgbColor::from_u32(0x908CAA),
                accent: RgbColor::from_u32(0xEBBCBA),
                success: RgbColor::from_u32(0x9CCFD8),
                warning: RgbColor::from_u32(0xF6C177),
                danger: RgbColor::from_u32(0xEB6F92),
                term_bg: RgbColor::from_u32(0x191724),
                term_fg: RgbColor::from_u32(0xE0DEF4),
                cursor: RgbColor::from_u32(0xEBBCBA),
                cursor_text: RgbColor::from_u32(0x191724),
                selection_bg: RgbColor::from_u32(0x403D52),
                selection_fg: RgbColor::from_u32(0xE0DEF4),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x26233A),
                red: RgbColor::from_u32(0xEB6F92),
                green: RgbColor::from_u32(0x31748F),
                yellow: RgbColor::from_u32(0xF6C177),
                blue: RgbColor::from_u32(0x9CCFD8),
                magenta: RgbColor::from_u32(0xC4A7E7),
                cyan: RgbColor::from_u32(0xEBBCBA),
                white: RgbColor::from_u32(0xE0DEF4),
                bright_black: RgbColor::from_u32(0x6E6A86),
                bright_red: RgbColor::from_u32(0xEB6F92),
                bright_green: RgbColor::from_u32(0x31748F),
                bright_yellow: RgbColor::from_u32(0xF6C177),
                bright_blue: RgbColor::from_u32(0x9CCFD8),
                bright_magenta: RgbColor::from_u32(0xC4A7E7),
                bright_cyan: RgbColor::from_u32(0xEBBCBA),
                bright_white: RgbColor::from_u32(0xE0DEF4),
            },
        }
    }

    /// Built-in `Gruvbox Dark` theme matching `docs/design-spec.md` §4.8 verbatim.
    pub fn gruvbox_dark() -> Self {
        Self {
            id: "gruvbox-dark".to_string(),
            name: "Gruvbox Dark".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.85,
            default_chrome_opacity: 0.82,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x282828),
                surface: RgbColor::from_u32(0x1D2021),
                elevated: RgbColor::from_u32(0x3C3836),
                border: RgbColor::from_u32(0x504945),
                text: RgbColor::from_u32(0xEBDBB2),
                text_muted: RgbColor::from_u32(0xA89984),
                accent: RgbColor::from_u32(0xFE8019),
                success: RgbColor::from_u32(0xB8BB26),
                warning: RgbColor::from_u32(0xFABD2F),
                danger: RgbColor::from_u32(0xFB4934),
                term_bg: RgbColor::from_u32(0x282828),
                term_fg: RgbColor::from_u32(0xEBDBB2),
                cursor: RgbColor::from_u32(0xEBDBB2),
                cursor_text: RgbColor::from_u32(0x282828),
                selection_bg: RgbColor::from_u32(0x504945),
                selection_fg: RgbColor::from_u32(0xEBDBB2),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x282828),
                red: RgbColor::from_u32(0xCC241D),
                green: RgbColor::from_u32(0x98971A),
                yellow: RgbColor::from_u32(0xD79921),
                blue: RgbColor::from_u32(0x458588),
                magenta: RgbColor::from_u32(0xB16286),
                cyan: RgbColor::from_u32(0x689D6A),
                white: RgbColor::from_u32(0xA89984),
                bright_black: RgbColor::from_u32(0x928374),
                bright_red: RgbColor::from_u32(0xFB4934),
                bright_green: RgbColor::from_u32(0xB8BB26),
                bright_yellow: RgbColor::from_u32(0xFABD2F),
                bright_blue: RgbColor::from_u32(0x83A598),
                bright_magenta: RgbColor::from_u32(0xD3869B),
                bright_cyan: RgbColor::from_u32(0x8EC07C),
                bright_white: RgbColor::from_u32(0xEBDBB2),
            },
        }
    }

    /// Returns all 8 curated built-in themes in canonical display order.
    pub fn builtins() -> Vec<Self> {
        vec![
            Self::pawsh_obsidian(),
            Self::tokyo_night(),
            Self::catppuccin_mocha(),
            Self::catppuccin_latte(),
            Self::dracula(),
            Self::nord(),
            Self::rose_pine(),
            Self::gruvbox_dark(),
        ]
    }
}

/// Registry managing all 8 curated built-in themes plus user-customized themes.
#[derive(Clone, Debug)]
pub struct ThemeRegistry {
    themes: BTreeMap<String, Theme>,
}

impl Default for ThemeRegistry {
    fn default() -> Self {
        Self::with_builtins()
    }
}

impl ThemeRegistry {
    /// Constructs a registry populated with all 8 curated built-in Pawsh themes.
    pub fn with_builtins() -> Self {
        let mut themes = BTreeMap::new();
        for theme in Theme::builtins() {
            themes.insert(theme.id.clone(), theme);
        }
        Self { themes }
    }

    /// Returns the pristine built-in definition for `id`, if `id` is a built-in theme.
    pub fn builtin_theme(id: &str) -> Option<Theme> {
        match id {
            "pawsh-obsidian" => Some(Theme::pawsh_obsidian()),
            "tokyo-night" => Some(Theme::tokyo_night()),
            "catppuccin-mocha" => Some(Theme::catppuccin_mocha()),
            "catppuccin-latte" => Some(Theme::catppuccin_latte()),
            "dracula" => Some(Theme::dracula()),
            "nord" => Some(Theme::nord()),
            "rose-pine" => Some(Theme::rose_pine()),
            "gruvbox-dark" => Some(Theme::gruvbox_dark()),
            _ => None,
        }
    }

    /// Returns `true` if `id` corresponds to one of the 8 built-in themes.
    pub fn is_builtin_id(id: &str) -> bool {
        BUILTIN_THEME_IDS.contains(&id)
    }

    /// Looks up a theme by identifier.
    pub fn get(&self, id: &str) -> Option<&Theme> {
        self.themes.get(id)
    }

    /// Mutably looks up a theme by identifier.
    pub fn get_mut(&mut self, id: &str) -> Option<&mut Theme> {
        self.themes.get_mut(id)
    }

    /// Looks up a theme by identifier, falling back to `Pawsh Obsidian`.
    pub fn get_or_default(&self, id: &str) -> Theme {
        self.themes
            .get(id)
            .cloned()
            .or_else(|| self.themes.get("pawsh-obsidian").cloned())
            .unwrap_or_else(Theme::pawsh_obsidian)
    }

    /// Lists all registered themes with the 8 built-in presets first in canonical
    /// `docs/design-spec.md` §4 order, followed by user custom themes sorted by ID.
    pub fn list(&self) -> Vec<&Theme> {
        let mut ordered = Vec::with_capacity(self.themes.len());
        for id in BUILTIN_THEME_IDS {
            if let Some(theme) = self.themes.get(id) {
                ordered.push(theme);
            }
        }
        for (id, theme) in &self.themes {
            if !Self::is_builtin_id(id) {
                ordered.push(theme);
            }
        }
        ordered
    }

    /// Returns `true` if `id` is a built-in theme whose colors or metadata have been customized.
    pub fn is_modified_builtin(&self, id: &str) -> bool {
        let Some(pristine) = Self::builtin_theme(id) else {
            return false;
        };
        match self.themes.get(id) {
            Some(current) => !current.visual_eq(&pristine),
            None => false,
        }
    }

    /// Returns all custom themes plus any modified built-in overrides that should be persisted.
    pub fn custom_themes(&self) -> Vec<&Theme> {
        self.themes
            .iter()
            .filter(|(id, _)| !Self::is_builtin_id(id) || self.is_modified_builtin(id))
            .map(|(_, theme)| theme)
            .collect()
    }

    /// Inserts or replaces a theme in the registry (backward-compatible helper).
    pub fn upsert(&mut self, theme: Theme) {
        self.themes.insert(theme.id.clone(), theme);
    }

    /// Inserts or updates a user-customized theme (or an in-place customization of a
    /// built-in theme). Ensures `id` is non-empty, opacities are clamped, and `builtin`
    /// is marked `false`.
    pub fn upsert_custom(&mut self, mut theme: Theme) -> Theme {
        if theme.id.trim().is_empty() {
            theme.id = slugify_theme_id(&theme.name);
        }
        theme = theme.clamped();
        theme.builtin = false;
        self.themes.insert(theme.id.clone(), theme.clone());
        theme
    }

    /// Creates a mutable custom copy of an existing theme with an explicit `new_id` and `new_name`.
    pub fn duplicate(
        &mut self,
        source_id: &str,
        new_id: String,
        new_name: String,
    ) -> Option<Theme> {
        let mut copy = self.themes.get(source_id)?.clone();
        copy.id = if new_id.trim().is_empty() {
            self.unique_slug_for(&new_name)
        } else {
            new_id
        };
        copy.name = new_name;
        copy.builtin = false;
        self.themes.insert(copy.id.clone(), copy.clone());
        Some(copy)
    }

    /// Duplicates `source_id` under `new_name`, automatically generating a unique
    /// filesystem-safe slug ID.
    pub fn duplicate_theme(
        &mut self,
        source_id: &str,
        new_name: impl Into<String>,
    ) -> Option<Theme> {
        let source = self.themes.get(source_id)?.clone();
        let requested_name = new_name.into();
        let final_name = if requested_name.trim().is_empty() {
            format!("{} (Custom)", source.name)
        } else {
            requested_name.trim().to_string()
        };
        let new_id = self.unique_slug_for(&final_name);
        let mut copy = source;
        copy.id = new_id;
        copy.name = final_name;
        copy.builtin = false;
        self.themes.insert(copy.id.clone(), copy.clone());
        Some(copy)
    }

    /// Restores a built-in theme to its pristine specification from `docs/design-spec.md` §4.
    /// Returns `None` if `id` is not a built-in theme.
    pub fn reset_to_builtin(&mut self, id: &str) -> Option<Theme> {
        let pristine = Self::builtin_theme(id)?;
        self.themes.insert(pristine.id.clone(), pristine.clone());
        Some(pristine)
    }

    /// Deletes a user-created custom theme. Built-in themes cannot be deleted
    /// (use [`Self::reset_to_builtin`] to revert a customized built-in theme).
    pub fn delete_custom(&mut self, id: &str) -> bool {
        if Self::is_builtin_id(id) {
            return false;
        }
        match self.themes.get(id) {
            Some(t) if !t.builtin => self.themes.remove(id).is_some(),
            _ => false,
        }
    }

    /// Backward-compatible alias for [`Self::delete_custom`].
    pub fn remove_custom(&mut self, id: &str) -> bool {
        self.delete_custom(id)
    }

    /// Exports the theme identified by `id` as pretty-printed TOML.
    pub fn export_theme_toml(&self, id: &str) -> Result<String, ThemeError> {
        let theme = self
            .themes
            .get(id)
            .ok_or_else(|| ThemeError::NotFound(id.to_string()))?;
        Ok(toml::to_string_pretty(theme)?)
    }

    /// Exports the theme identified by `id` as pretty-printed JSON.
    pub fn export_theme_json(&self, id: &str) -> Result<String, ThemeError> {
        let theme = self
            .themes
            .get(id)
            .ok_or_else(|| ThemeError::NotFound(id.to_string()))?;
        Ok(serde_json::to_string_pretty(theme)?)
    }

    /// Parses and validates a theme definition from a JSON or TOML string without
    /// modifying any registry state.
    pub fn parse_theme_str(input: &str) -> Result<Theme, ThemeError> {
        let trimmed = input.trim().trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            return Err(ThemeError::Validation("theme input is empty".to_string()));
        }

        let mut theme: Theme = if trimmed.starts_with('{') {
            serde_json::from_str(trimmed)?
        } else {
            toml::from_str(trimmed)?
        };

        theme.name = theme.name.trim().to_string();
        if theme.id.trim().is_empty() && !theme.name.is_empty() {
            theme.id = slugify_theme_id(&theme.name);
        } else {
            theme.id = theme.id.trim().to_string();
        }
        theme.builtin = false;

        theme.validate().map_err(ThemeError::Validation)?;
        Ok(theme.clamped())
    }

    /// Auto-detects JSON or TOML, validates all color and metadata fields, and
    /// registers the imported theme into this registry.
    pub fn import_theme_str(&mut self, input: &str) -> Result<Theme, ThemeError> {
        let theme = Self::parse_theme_str(input)?;
        Ok(self.upsert_custom(theme))
    }

    fn unique_slug_for(&self, name: &str) -> String {
        let base = slugify_theme_id(name);
        if !self.themes.contains_key(&base) && !Self::is_builtin_id(&base) {
            return base;
        }
        let mut suffix = 2u32;
        loop {
            let candidate = format!("{base}-{suffix}");
            if !self.themes.contains_key(&candidate) && !Self::is_builtin_id(&candidate) {
                return candidate;
            }
            suffix += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ThemeColorSlot, meets_wcag_aa};
    use std::collections::HashSet;

    struct ThemeSpecExpectation<'a> {
        id: &'a str,
        name: &'a str,
        is_light: bool,
        win_opacity: f32,
        chrome_opacity: f32,
        ui_hex: [&'a str; 10],
        term_hex: [&'a str; 4],
        ansi_hex: [&'a str; 16],
    }

    fn assert_theme_spec(theme: &Theme, exp: ThemeSpecExpectation<'_>) {
        assert_eq!(theme.id, exp.id);
        assert_eq!(theme.name, exp.name);
        assert_eq!(theme.is_light, exp.is_light);
        assert!(theme.builtin);
        assert!((theme.default_window_opacity - exp.win_opacity).abs() < 1e-6);
        assert!((theme.default_chrome_opacity - exp.chrome_opacity).abs() < 1e-6);
        assert!(theme.validate().is_ok());

        for (slot, expected_hex) in ThemeColorSlot::UI_SLOTS.iter().zip(exp.ui_hex.iter()) {
            assert_eq!(
                theme.get_color(*slot).unwrap().to_hex(),
                *expected_hex,
                "theme {} slot {:?}",
                exp.id,
                slot
            );
        }

        for (slot, expected_hex) in ThemeColorSlot::TERMINAL_SLOTS
            .iter()
            .zip(exp.term_hex.iter())
        {
            assert_eq!(
                theme.get_color(*slot).unwrap().to_hex(),
                *expected_hex,
                "theme {} slot {:?}",
                exp.id,
                slot
            );
        }

        for (idx, expected_hex) in exp.ansi_hex.iter().enumerate() {
            assert_eq!(
                theme.ansi.get(idx as u8).unwrap().to_hex(),
                *expected_hex,
                "theme {} ansi[{idx}]",
                exp.id
            );
        }

        // Every curated theme must satisfy high text contrast (>= WCAG AA, in fact >= 7:1).
        assert!(meets_wcag_aa(theme.colors.text, theme.colors.bg));
        assert!(meets_wcag_aa(theme.colors.term_fg, theme.colors.term_bg));
        assert!(
            theme.terminal_contrast_ratio() >= 7.0,
            "theme {} terminal contrast was {:.2}",
            exp.id,
            theme.terminal_contrast_ratio()
        );
    }

    #[test]
    fn all_eight_builtin_themes_match_design_spec_verbatim() {
        let reg = ThemeRegistry::with_builtins();
        let all = reg.list();
        assert_eq!(all.len(), 8);

        let ids: Vec<&str> = all.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids, BUILTIN_THEME_IDS);
        let unique: HashSet<&str> = ids.iter().copied().collect();
        assert_eq!(unique.len(), 8);

        // Exactly Catppuccin Latte is light.
        let light_ids: Vec<&str> = all
            .iter()
            .filter(|t| t.is_light)
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(light_ids, vec!["catppuccin-latte"]);

        // 4.1 Pawsh Obsidian
        assert_theme_spec(
            reg.get("pawsh-obsidian").unwrap(),
            ThemeSpecExpectation {
                id: "pawsh-obsidian",
                name: "Pawsh Obsidian",
                is_light: false,
                win_opacity: 0.82,
                chrome_opacity: 0.78,
                ui_hex: [
                    "#0B0E14", "#111621", "#1A2130", "#2A3449", "#E6EDF7", "#8492AA", "#60A5FA",
                    "#34D399", "#FBBF24", "#F87171",
                ],
                term_hex: ["#0B0E14", "#E6EDF7", "#60A5FA", "#263B5E"],
                ansi_hex: [
                    "#161B26", "#F87171", "#34D399", "#FBBF24", "#60A5FA", "#C084FC", "#22D3EE",
                    "#CBD5E1", "#4B5972", "#FCA5A5", "#6EE7B7", "#FDE68A", "#93C5FD", "#D8B4FE",
                    "#67E8F9", "#F8FAFC",
                ],
            },
        );

        // 4.2 Tokyo Night
        assert_theme_spec(
            reg.get("tokyo-night").unwrap(),
            ThemeSpecExpectation {
                id: "tokyo-night",
                name: "Tokyo Night",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#1A1B26", "#16161E", "#24283B", "#3B4261", "#C0CAF5", "#787C99", "#7AA2F7",
                    "#9ECE6A", "#E0AF68", "#F7768E",
                ],
                term_hex: ["#1A1B26", "#C0CAF5", "#C0CAF5", "#283457"],
                ansi_hex: [
                    "#15161E", "#F7768E", "#9ECE6A", "#E0AF68", "#7AA2F7", "#BB9AF7", "#7DCFFF",
                    "#A9B1D6", "#414868", "#FF899D", "#9FE044", "#FABA4A", "#8DB0FF", "#C7A9FF",
                    "#A4DAFF", "#C0CAF5",
                ],
            },
        );

        // 4.3 Catppuccin Mocha
        assert_theme_spec(
            reg.get("catppuccin-mocha").unwrap(),
            ThemeSpecExpectation {
                id: "catppuccin-mocha",
                name: "Catppuccin Mocha",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#1E1E2E", "#181825", "#313244", "#45475A", "#CDD6F4", "#A6ADC8", "#CBA6F7",
                    "#A6E3A1", "#F9E2AF", "#F38BA8",
                ],
                term_hex: ["#1E1E2E", "#CDD6F4", "#F5E0DC", "#45475A"],
                ansi_hex: [
                    "#45475A", "#F38BA8", "#A6E3A1", "#F9E2AF", "#89B4FA", "#F5C2E7", "#94E2D5",
                    "#BAC2DE", "#585B70", "#F38BA8", "#A6E3A1", "#F9E2AF", "#89B4FA", "#F5C2E7",
                    "#94E2D5", "#CDD6F4",
                ],
            },
        );

        // 4.4 Catppuccin Latte (Light)
        assert_theme_spec(
            reg.get("catppuccin-latte").unwrap(),
            ThemeSpecExpectation {
                id: "catppuccin-latte",
                name: "Catppuccin Latte",
                is_light: true,
                win_opacity: 0.88,
                chrome_opacity: 0.86,
                ui_hex: [
                    "#EFF1F5", "#E6E9EF", "#F7F8FB", "#BCC0CC", "#4C4F69", "#6C6F85", "#8839EF",
                    "#40A02B", "#DF8E1D", "#D20F39",
                ],
                term_hex: ["#EFF1F5", "#4C4F69", "#DC8A78", "#CCD0DA"],
                ansi_hex: [
                    "#5C5F77", "#D20F39", "#40A02B", "#DF8E1D", "#1E66F5", "#EA76CB", "#179299",
                    "#ACB0BE", "#6C6F85", "#D20F39", "#40A02B", "#DF8E1D", "#1E66F5", "#EA76CB",
                    "#179299", "#BCC0CC",
                ],
            },
        );

        // 4.5 Dracula
        assert_theme_spec(
            reg.get("dracula").unwrap(),
            ThemeSpecExpectation {
                id: "dracula",
                name: "Dracula",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#282A36", "#21222C", "#343746", "#44475A", "#F8F8F2", "#8B94B8", "#BD93F9",
                    "#50FA7B", "#FFB86C", "#FF5555",
                ],
                term_hex: ["#282A36", "#F8F8F2", "#F8F8F2", "#44475A"],
                ansi_hex: [
                    "#21222C", "#FF5555", "#50FA7B", "#F1FA8C", "#BD93F9", "#FF79C6", "#8BE9FD",
                    "#F8F8F2", "#6272A4", "#FF6E6E", "#69FF94", "#FFFFA5", "#D6ACFF", "#FF92DF",
                    "#A4FFFF", "#FFFFFF",
                ],
            },
        );

        // 4.6 Nord
        assert_theme_spec(
            reg.get("nord").unwrap(),
            ThemeSpecExpectation {
                id: "nord",
                name: "Nord",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#2E3440", "#272C36", "#3B4252", "#4C566A", "#ECEFF4", "#9AA5B8", "#88C0D0",
                    "#A3BE8C", "#EBCB8B", "#BF616A",
                ],
                term_hex: ["#2E3440", "#D8DEE9", "#D8DEE9", "#434C5E"],
                ansi_hex: [
                    "#3B4252", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD", "#88C0D0",
                    "#E5E9F0", "#4C566A", "#BF616A", "#A3BE8C", "#EBCB8B", "#81A1C1", "#B48EAD",
                    "#8FBCBB", "#ECEFF4",
                ],
            },
        );

        // 4.7 Rosé Pine
        assert_theme_spec(
            reg.get("rose-pine").unwrap(),
            ThemeSpecExpectation {
                id: "rose-pine",
                name: "Rosé Pine",
                is_light: false,
                win_opacity: 0.84,
                chrome_opacity: 0.80,
                ui_hex: [
                    "#191724", "#1F1D2E", "#26233A", "#403D52", "#E0DEF4", "#908CAA", "#EBBCBA",
                    "#9CCFD8", "#F6C177", "#EB6F92",
                ],
                term_hex: ["#191724", "#E0DEF4", "#EBBCBA", "#403D52"],
                ansi_hex: [
                    "#26233A", "#EB6F92", "#31748F", "#F6C177", "#9CCFD8", "#C4A7E7", "#EBBCBA",
                    "#E0DEF4", "#6E6A86", "#EB6F92", "#31748F", "#F6C177", "#9CCFD8", "#C4A7E7",
                    "#EBBCBA", "#E0DEF4",
                ],
            },
        );

        // 4.8 Gruvbox Dark
        assert_theme_spec(
            reg.get("gruvbox-dark").unwrap(),
            ThemeSpecExpectation {
                id: "gruvbox-dark",
                name: "Gruvbox Dark",
                is_light: false,
                win_opacity: 0.85,
                chrome_opacity: 0.82,
                ui_hex: [
                    "#282828", "#1D2021", "#3C3836", "#504945", "#EBDBB2", "#A89984", "#FE8019",
                    "#B8BB26", "#FABD2F", "#FB4934",
                ],
                term_hex: ["#282828", "#EBDBB2", "#EBDBB2", "#504945"],
                ansi_hex: [
                    "#282828", "#CC241D", "#98971A", "#D79921", "#458588", "#B16286", "#689D6A",
                    "#A89984", "#928374", "#FB4934", "#B8BB26", "#FABD2F", "#83A598", "#D3869B",
                    "#8EC07C", "#EBDBB2",
                ],
            },
        );
    }

    #[test]
    fn theme_toml_and_json_roundtrip_for_all_builtins() {
        let reg = ThemeRegistry::with_builtins();
        for id in BUILTIN_THEME_IDS {
            let expected = reg.get(id).unwrap();

            let toml_text = reg.export_theme_toml(id).unwrap();
            let from_toml: Theme = toml::from_str(&toml_text).unwrap();
            assert_eq!(&from_toml, expected, "TOML roundtrip failed for {id}");

            let json_text = reg.export_theme_json(id).unwrap();
            let from_json: Theme = serde_json::from_str(&json_text).unwrap();
            assert_eq!(&from_json, expected, "JSON roundtrip failed for {id}");
        }
        assert!(matches!(
            reg.export_theme_toml("nonexistent"),
            Err(ThemeError::NotFound(_))
        ));
    }

    #[test]
    fn duplicate_customize_reset_and_delete_custom() {
        let mut reg = ThemeRegistry::with_builtins();

        // Duplicate with automatic unique slug generation.
        let copy1 = reg.duplicate_theme("tokyo-night", "Tokyo Neon").unwrap();
        assert_eq!(copy1.id, "tokyo-neon");
        assert_eq!(copy1.name, "Tokyo Neon");
        assert!(!copy1.builtin);
        assert_eq!(copy1.colors, reg.get("tokyo-night").unwrap().colors);

        let copy2 = reg.duplicate_theme("tokyo-night", "Tokyo Neon").unwrap();
        assert_eq!(copy2.id, "tokyo-neon-2");

        // Customize a color slot on the custom copy.
        let neon_pink = RgbColor::from_u32(0xFF2A85);
        let customized = copy1.with_color_override(ThemeColorSlot::Accent, neon_pink);
        reg.upsert_custom(customized);
        assert_eq!(reg.get("tokyo-neon").unwrap().colors.accent, neon_pink);

        // Customize a built-in theme in place and reset back to pristine built-in.
        let modified_builtin = reg
            .get("pawsh-obsidian")
            .unwrap()
            .with_color_override(ThemeColorSlot::Ansi(4), neon_pink);
        reg.upsert_custom(modified_builtin);
        assert!(reg.is_modified_builtin("pawsh-obsidian"));
        assert_eq!(reg.get("pawsh-obsidian").unwrap().ansi.blue, neon_pink);
        // Built-in themes cannot be deleted even when customized.
        assert!(!reg.delete_custom("pawsh-obsidian"));
        assert!(reg.get("pawsh-obsidian").is_some());

        let restored = reg.reset_to_builtin("pawsh-obsidian").unwrap();
        assert!(restored.builtin);
        assert!(!reg.is_modified_builtin("pawsh-obsidian"));
        assert_eq!(restored.ansi.blue, RgbColor::from_u32(0x60A5FA));

        // Resetting a custom theme returns None.
        assert!(reg.reset_to_builtin("tokyo-neon").is_none());

        // Deleting custom themes succeeds and removes them.
        assert!(reg.delete_custom("tokyo-neon"));
        assert!(!reg.delete_custom("tokyo-neon"));
        assert!(reg.get("tokyo-neon").is_none());

        // get_or_default falls back to Pawsh Obsidian.
        assert_eq!(reg.get_or_default("deleted-id").id, "pawsh-obsidian");
    }

    #[test]
    fn import_theme_str_auto_detects_json_and_toml_and_validates() {
        let mut source = ThemeRegistry::with_builtins();
        let custom = source
            .duplicate_theme("nord", "Arctic Glass")
            .unwrap()
            .with_color_override(ThemeColorSlot::Accent, RgbColor::from_u32(0x00E5FF));
        source.upsert_custom(custom.clone());

        let toml_export = source.export_theme_toml(&custom.id).unwrap();
        let json_export = source.export_theme_json(&custom.id).unwrap();

        let mut target_toml = ThemeRegistry::with_builtins();
        let imported_toml = target_toml.import_theme_str(&toml_export).unwrap();
        assert_eq!(imported_toml.id, "arctic-glass");
        assert_eq!(imported_toml.colors.accent, RgbColor::from_u32(0x00E5FF));
        assert!(!imported_toml.builtin);

        let mut target_json = ThemeRegistry::with_builtins();
        let imported_json = target_json.import_theme_str(&json_export).unwrap();
        assert_eq!(imported_json, imported_toml);

        // Minimal hand-written JSON using `selection` alias without id/cursor_text/selection_fg.
        let minimal_json = r##"{
            "name": "Midnight Mint",
            "is_light": false,
            "colors": {
                "bg": "#0D1117",
                "surface": "#161B22",
                "elevated": "#21262D",
                "border": "#30363D",
                "text": "#F0F6FC",
                "text_muted": "#8B949E",
                "accent": "#3FB950",
                "success": "#3FB950",
                "warning": "#D29922",
                "danger": "#F85149",
                "term_bg": "#0D1117",
                "term_fg": "#F0F6FC",
                "cursor": "#3FB950",
                "selection": "#1F3A2B"
            },
            "ansi": {
                "black": "#0D1117",
                "red": "#F85149",
                "green": "#3FB950",
                "yellow": "#D29922",
                "blue": "#58A6FF",
                "magenta": "#BC8CFF",
                "cyan": "#39C5CF",
                "white": "#B1BAC4",
                "bright_black": "#6E7681",
                "bright_red": "#FFA198",
                "bright_green": "#56D364",
                "bright_yellow": "#E3B341",
                "bright_blue": "#79C0FF",
                "bright_magenta": "#D2A8FF",
                "bright_cyan": "#56D4DD",
                "bright_white": "#F0F6FC"
            }
        }"##;
        let imported_min = target_json.import_theme_str(minimal_json).unwrap();
        assert_eq!(imported_min.id, "midnight-mint");
        assert_eq!(
            imported_min.colors.selection_bg,
            RgbColor::from_u32(0x1F3A2B)
        );
        assert_eq!(
            imported_min.colors.cursor_text,
            RgbColor::from_u32(0x0D1117)
        );
        assert_eq!(
            imported_min.colors.selection_fg,
            RgbColor::from_u32(0xF0F6FC)
        );

        // Invalid hex color is rejected in both JSON and TOML.
        let bad_hex_json = minimal_json.replace("#3FB950", "#ZZZZZZ");
        assert!(target_json.import_theme_str(&bad_hex_json).is_err());

        let bad_hex_toml = toml_export.replace("#00E5FF", "#12345");
        assert!(target_toml.import_theme_str(&bad_hex_toml).is_err());

        // Invalid path-traversal ID is rejected.
        let bad_id_toml = toml_export.replace("arctic-glass", "../evil");
        assert!(matches!(
            target_toml.import_theme_str(&bad_id_toml),
            Err(ThemeError::Validation(_))
        ));

        // Empty input and out-of-range opacity are rejected.
        assert!(matches!(
            target_toml.import_theme_str("   "),
            Err(ThemeError::Validation(_))
        ));
        let bad_opacity_toml = toml_export.replace(
            "default_window_opacity = 0.84",
            "default_window_opacity = 1.5",
        );
        assert!(matches!(
            target_toml.import_theme_str(&bad_opacity_toml),
            Err(ThemeError::Validation(_))
        ));
    }
}
