//! Core color palette & window surface descriptors shared between Core rendering and
//! appearance plugins (`pawsh.themes`, `pawsh.window_effects`).
//!
//! Core itself defines ONLY a single neutral opaque dark default palette (`ThemePalette::core_default`)
//! and opaque surface style (`SurfaceStyle::core_opaque`). Curated theme catalogs and OS acrylic
//! vibrancy controls live exclusively in their respective plugins.

use crate::color::{RgbColor, contrast_ratio, hsl_to_rgb, rgb_to_hsl};
use serde::{Deserialize, Deserializer, Serialize};

/// Visual tone classification of a palette.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeTone {
    #[default]
    Dark,
    Light,
}

impl ThemeTone {
    #[inline]
    pub const fn is_light(self) -> bool {
        matches!(self, Self::Light)
    }

    #[inline]
    pub const fn from_is_light(is_light: bool) -> Self {
        if is_light { Self::Light } else { Self::Dark }
    }
}

/// Operating system high-contrast accessibility state with optional tone preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SystemHighContrast {
    pub active: bool,
    pub preferred_tone: Option<ThemeTone>,
}

impl SystemHighContrast {
    /// Returns an inactive high-contrast state.
    #[inline]
    pub const fn inactive() -> Self {
        Self {
            active: false,
            preferred_tone: None,
        }
    }

    /// Returns an active high-contrast state with an optional preferred tone.
    #[inline]
    pub const fn active_with_tone(tone: Option<ThemeTone>) -> Self {
        Self {
            active: true,
            preferred_tone: tone,
        }
    }

    /// Resolves the effective tone, preferring `self.preferred_tone` over `fallback_tone`.
    #[inline]
    pub const fn effective_tone(self, fallback_tone: ThemeTone) -> ThemeTone {
        match self.preferred_tone {
            Some(tone) => tone,
            None => fallback_tone,
        }
    }
}

/// Window backdrop compositing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropMode {
    /// OS-native acrylic / vibrancy blur (`NSVisualEffectView`, Windows Acrylic, Linux blur).
    Acrylic,
    /// Translucent background without OS backdrop blur.
    Transparent,
    /// Solid opaque window surface (Core default when `pawsh.window_effects` is disabled).
    #[default]
    Opaque,
}

impl BackdropMode {
    pub const ALL: [Self; 3] = [Self::Acrylic, Self::Transparent, Self::Opaque];

    /// Cycles `Acrylic -> Transparent -> Opaque -> Acrylic`.
    pub const fn cycle(self) -> Self {
        match self {
            Self::Acrylic => Self::Transparent,
            Self::Transparent => Self::Opaque,
            Self::Opaque => Self::Acrylic,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Acrylic => "Acrylic",
            Self::Transparent => "Transparent",
            Self::Opaque => "Opaque",
        }
    }
}

/// Window surface styling parameters (opaque by default in Core; decorated by `pawsh.window_effects`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SurfaceStyle {
    pub backdrop_mode: BackdropMode,
    /// Terminal background opacity (`0.45..=1.00`).
    pub window_opacity: f32,
    /// Chrome surface opacity (`0.40..=1.00`).
    pub chrome_opacity: f32,
    /// Inner padding around each terminal viewport in logical pixels (`0.0..=32.0`).
    pub terminal_padding: f32,
    /// Whether to render a subtle accent glow ring on focused panes.
    pub focus_glow: bool,
    /// Whether to apply a subtle dimming veil over unfocused split panes.
    pub dim_unfocused_panes: bool,
    /// Preferred blur radius hint for platforms that accept a numeric radius.
    pub blur_radius: f32,
}

impl Default for SurfaceStyle {
    fn default() -> Self {
        Self::core_opaque()
    }
}

impl SurfaceStyle {
    pub const MIN_WINDOW_OPACITY: f32 = 0.45;
    pub const MIN_CHROME_OPACITY: f32 = 0.40;
    pub const MAX_OPACITY: f32 = 1.0;
    pub const MIN_TERMINAL_PADDING: f32 = 0.0;
    pub const MAX_TERMINAL_PADDING: f32 = 32.0;
    pub const MIN_BLUR_RADIUS: f32 = 0.0;
    pub const MAX_BLUR_RADIUS: f32 = 64.0;
    pub const TRANSPARENT_CHROME_OPACITY_FLOOR: f32 = 0.72;
    pub const DARK_LEGIBILITY_CAUTION: f32 = 0.58;
    pub const LIGHT_LEGIBILITY_CAUTION: f32 = 0.70;

    /// Pure opaque macOS Terminal.app baseline used when `pawsh.window_effects` is disabled.
    pub const fn core_opaque() -> Self {
        Self {
            backdrop_mode: BackdropMode::Opaque,
            window_opacity: 1.0,
            chrome_opacity: 1.0,
            terminal_padding: 8.0,
            focus_glow: false,
            dim_unfocused_panes: false,
            blur_radius: 0.0,
        }
    }

    /// Default layered acrylic settings used when `pawsh.window_effects` is enabled.
    pub const fn acrylic_default() -> Self {
        Self {
            backdrop_mode: BackdropMode::Acrylic,
            window_opacity: 0.82,
            chrome_opacity: 0.78,
            terminal_padding: 12.0,
            focus_glow: true,
            dim_unfocused_panes: true,
            blur_radius: 24.0,
        }
    }

    /// Returns a clamped copy with all numeric fields kept inside safe UI bounds.
    pub fn clamped(&self) -> Self {
        let fallback = Self::acrylic_default();
        Self {
            backdrop_mode: self.backdrop_mode,
            window_opacity: clamp_finite(
                self.window_opacity,
                fallback.window_opacity,
                Self::MIN_WINDOW_OPACITY,
                Self::MAX_OPACITY,
            ),
            chrome_opacity: clamp_finite(
                self.chrome_opacity,
                fallback.chrome_opacity,
                Self::MIN_CHROME_OPACITY,
                Self::MAX_OPACITY,
            ),
            terminal_padding: clamp_finite(
                self.terminal_padding,
                fallback.terminal_padding,
                Self::MIN_TERMINAL_PADDING,
                Self::MAX_TERMINAL_PADDING,
            ),
            focus_glow: self.focus_glow,
            dim_unfocused_panes: self.dim_unfocused_panes,
            blur_radius: clamp_finite(
                self.blur_radius,
                fallback.blur_radius,
                Self::MIN_BLUR_RADIUS,
                Self::MAX_BLUR_RADIUS,
            ),
        }
    }

    /// Effective terminal canvas opacity honoring [`BackdropMode`] rules.
    pub fn effective_window_opacity(&self) -> f32 {
        let clamped = self.clamped();
        match clamped.backdrop_mode {
            BackdropMode::Opaque => 1.0,
            BackdropMode::Acrylic | BackdropMode::Transparent => clamped.window_opacity,
        }
    }

    /// Effective chrome opacity honoring [`BackdropMode`] rules.
    pub fn effective_chrome_opacity(&self) -> f32 {
        let clamped = self.clamped();
        match clamped.backdrop_mode {
            BackdropMode::Opaque => 1.0,
            BackdropMode::Acrylic => clamped.chrome_opacity,
            BackdropMode::Transparent => clamped
                .chrome_opacity
                .max(Self::TRANSPARENT_CHROME_OPACITY_FLOOR),
        }
    }

    /// Returns `true` when window opacity is below the recommended legibility threshold.
    pub fn is_low_legibility(&self, is_light: bool) -> bool {
        if self.backdrop_mode == BackdropMode::Opaque {
            return false;
        }
        let threshold = if is_light {
            Self::LIGHT_LEGIBILITY_CAUTION
        } else {
            Self::DARK_LEGIBILITY_CAUTION
        };
        self.effective_window_opacity() < threshold
    }

    /// Returns a copy updated with the given palette's recommended default opacities.
    pub fn with_palette_defaults(&self, palette: &ThemePalette) -> Self {
        let mut next = self.clone();
        next.window_opacity = palette.default_window_opacity;
        next.chrome_opacity = palette.default_chrome_opacity;
        next.clamped()
    }
}

/// Full 16-color ANSI palette (indices 0..=15).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnsiPalette {
    pub black: RgbColor,
    pub red: RgbColor,
    pub green: RgbColor,
    pub yellow: RgbColor,
    pub blue: RgbColor,
    pub magenta: RgbColor,
    pub cyan: RgbColor,
    pub white: RgbColor,
    pub bright_black: RgbColor,
    pub bright_red: RgbColor,
    pub bright_green: RgbColor,
    pub bright_yellow: RgbColor,
    pub bright_blue: RgbColor,
    pub bright_magenta: RgbColor,
    pub bright_cyan: RgbColor,
    pub bright_white: RgbColor,
}

impl AnsiPalette {
    pub const fn from_array(colors: [RgbColor; 16]) -> Self {
        Self {
            black: colors[0],
            red: colors[1],
            green: colors[2],
            yellow: colors[3],
            blue: colors[4],
            magenta: colors[5],
            cyan: colors[6],
            white: colors[7],
            bright_black: colors[8],
            bright_red: colors[9],
            bright_green: colors[10],
            bright_yellow: colors[11],
            bright_blue: colors[12],
            bright_magenta: colors[13],
            bright_cyan: colors[14],
            bright_white: colors[15],
        }
    }

    pub const fn as_array(&self) -> [RgbColor; 16] {
        [
            self.black,
            self.red,
            self.green,
            self.yellow,
            self.blue,
            self.magenta,
            self.cyan,
            self.white,
            self.bright_black,
            self.bright_red,
            self.bright_green,
            self.bright_yellow,
            self.bright_blue,
            self.bright_magenta,
            self.bright_cyan,
            self.bright_white,
        ]
    }

    pub fn get(&self, index: u8) -> Option<RgbColor> {
        self.as_array().get(index as usize).copied()
    }

    pub fn set(&mut self, index: u8, color: RgbColor) -> bool {
        let slot = match index {
            0 => &mut self.black,
            1 => &mut self.red,
            2 => &mut self.green,
            3 => &mut self.yellow,
            4 => &mut self.blue,
            5 => &mut self.magenta,
            6 => &mut self.cyan,
            7 => &mut self.white,
            8 => &mut self.bright_black,
            9 => &mut self.bright_red,
            10 => &mut self.bright_green,
            11 => &mut self.bright_yellow,
            12 => &mut self.bright_blue,
            13 => &mut self.bright_magenta,
            14 => &mut self.bright_cyan,
            15 => &mut self.bright_white,
            _ => return false,
        };
        *slot = color;
        true
    }
}

/// Complete UI chrome and terminal base color token set for a [`ThemePalette`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ThemeColors {
    pub bg: RgbColor,
    pub surface: RgbColor,
    pub elevated: RgbColor,
    pub border: RgbColor,
    pub text: RgbColor,
    pub text_muted: RgbColor,
    pub accent: RgbColor,
    pub success: RgbColor,
    pub warning: RgbColor,
    pub danger: RgbColor,
    pub term_bg: RgbColor,
    pub term_fg: RgbColor,
    pub cursor: RgbColor,
    pub cursor_text: RgbColor,
    pub selection_bg: RgbColor,
    pub selection_fg: RgbColor,
}

impl<'de> Deserialize<'de> for ThemeColors {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct RawThemeColors {
            bg: RgbColor,
            surface: RgbColor,
            elevated: RgbColor,
            border: RgbColor,
            text: RgbColor,
            text_muted: RgbColor,
            accent: RgbColor,
            success: RgbColor,
            warning: RgbColor,
            danger: RgbColor,
            term_bg: RgbColor,
            term_fg: RgbColor,
            cursor: RgbColor,
            #[serde(default)]
            cursor_text: Option<RgbColor>,
            #[serde(alias = "selection")]
            selection_bg: RgbColor,
            #[serde(default)]
            selection_fg: Option<RgbColor>,
        }

        let raw = RawThemeColors::deserialize(deserializer)?;
        Ok(Self {
            bg: raw.bg,
            surface: raw.surface,
            elevated: raw.elevated,
            border: raw.border,
            text: raw.text,
            text_muted: raw.text_muted,
            accent: raw.accent,
            success: raw.success,
            warning: raw.warning,
            danger: raw.danger,
            term_bg: raw.term_bg,
            term_fg: raw.term_fg,
            cursor: raw.cursor,
            cursor_text: raw.cursor_text.unwrap_or(raw.term_bg),
            selection_bg: raw.selection_bg,
            selection_fg: raw.selection_fg.unwrap_or(raw.term_fg),
        })
    }
}

/// Visual section grouping for [`ThemeColorSlot`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeColorGroup {
    Ui,
    Terminal,
    AnsiNormal,
    AnsiBright,
}

/// Addressable color slot covering all 10 UI tokens, terminal core tokens, and 16 ANSI colors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeColorSlot {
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
    TermBg,
    TermFg,
    Cursor,
    Selection,
    CursorText,
    SelectionFg,
    Ansi(u8),
}

impl ThemeColorSlot {
    pub const UI_SLOTS: [Self; 10] = [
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

    pub const TERMINAL_SLOTS: [Self; 4] =
        [Self::TermBg, Self::TermFg, Self::Cursor, Self::Selection];

    pub const ANSI_SLOTS: [Self; 16] = [
        Self::Ansi(0),
        Self::Ansi(1),
        Self::Ansi(2),
        Self::Ansi(3),
        Self::Ansi(4),
        Self::Ansi(5),
        Self::Ansi(6),
        Self::Ansi(7),
        Self::Ansi(8),
        Self::Ansi(9),
        Self::Ansi(10),
        Self::Ansi(11),
        Self::Ansi(12),
        Self::Ansi(13),
        Self::Ansi(14),
        Self::Ansi(15),
    ];

    pub const ALL: [Self; 30] = [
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
        Self::TermBg,
        Self::TermFg,
        Self::Cursor,
        Self::Selection,
        Self::Ansi(0),
        Self::Ansi(1),
        Self::Ansi(2),
        Self::Ansi(3),
        Self::Ansi(4),
        Self::Ansi(5),
        Self::Ansi(6),
        Self::Ansi(7),
        Self::Ansi(8),
        Self::Ansi(9),
        Self::Ansi(10),
        Self::Ansi(11),
        Self::Ansi(12),
        Self::Ansi(13),
        Self::Ansi(14),
        Self::Ansi(15),
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Bg => "Window Base",
            Self::Surface => "Frosted Chrome",
            Self::Elevated => "Elevated Surface",
            Self::Border => "Hairline Border",
            Self::Text => "Primary Text",
            Self::TextMuted => "Muted Text",
            Self::Accent => "Focus & Accent",
            Self::Success => "Success",
            Self::Warning => "Warning",
            Self::Danger => "Danger",
            Self::TermBg => "Terminal Background",
            Self::TermFg => "Terminal Foreground",
            Self::Cursor => "Cursor",
            Self::Selection => "Selection",
            Self::CursorText => "Cursor Text",
            Self::SelectionFg => "Selection Text",
            Self::Ansi(0) => "ANSI 0 — Black",
            Self::Ansi(1) => "ANSI 1 — Red",
            Self::Ansi(2) => "ANSI 2 — Green",
            Self::Ansi(3) => "ANSI 3 — Yellow",
            Self::Ansi(4) => "ANSI 4 — Blue",
            Self::Ansi(5) => "ANSI 5 — Magenta",
            Self::Ansi(6) => "ANSI 6 — Cyan",
            Self::Ansi(7) => "ANSI 7 — White",
            Self::Ansi(8) => "ANSI 8 — Bright Black",
            Self::Ansi(9) => "ANSI 9 — Bright Red",
            Self::Ansi(10) => "ANSI 10 — Bright Green",
            Self::Ansi(11) => "ANSI 11 — Bright Yellow",
            Self::Ansi(12) => "ANSI 12 — Bright Blue",
            Self::Ansi(13) => "ANSI 13 — Bright Magenta",
            Self::Ansi(14) => "ANSI 14 — Bright Cyan",
            Self::Ansi(15) => "ANSI 15 — Bright White",
            Self::Ansi(_) => "ANSI (Out of Range)",
        }
    }

    pub const fn key(self) -> &'static str {
        match self {
            Self::Bg => "bg",
            Self::Surface => "surface",
            Self::Elevated => "elevated",
            Self::Border => "border",
            Self::Text => "text",
            Self::TextMuted => "text_muted",
            Self::Accent => "accent",
            Self::Success => "success",
            Self::Warning => "warning",
            Self::Danger => "danger",
            Self::TermBg => "term_bg",
            Self::TermFg => "term_fg",
            Self::Cursor => "cursor",
            Self::Selection => "selection_bg",
            Self::CursorText => "cursor_text",
            Self::SelectionFg => "selection_fg",
            Self::Ansi(0) => "ansi.black",
            Self::Ansi(1) => "ansi.red",
            Self::Ansi(2) => "ansi.green",
            Self::Ansi(3) => "ansi.yellow",
            Self::Ansi(4) => "ansi.blue",
            Self::Ansi(5) => "ansi.magenta",
            Self::Ansi(6) => "ansi.cyan",
            Self::Ansi(7) => "ansi.white",
            Self::Ansi(8) => "ansi.bright_black",
            Self::Ansi(9) => "ansi.bright_red",
            Self::Ansi(10) => "ansi.bright_green",
            Self::Ansi(11) => "ansi.bright_yellow",
            Self::Ansi(12) => "ansi.bright_blue",
            Self::Ansi(13) => "ansi.bright_magenta",
            Self::Ansi(14) => "ansi.bright_cyan",
            Self::Ansi(15) => "ansi.bright_white",
            Self::Ansi(_) => "ansi.invalid",
        }
    }

    pub const fn group(self) -> ThemeColorGroup {
        match self {
            Self::Bg
            | Self::Surface
            | Self::Elevated
            | Self::Border
            | Self::Text
            | Self::TextMuted
            | Self::Accent
            | Self::Success
            | Self::Warning
            | Self::Danger => ThemeColorGroup::Ui,
            Self::TermBg
            | Self::TermFg
            | Self::Cursor
            | Self::Selection
            | Self::CursorText
            | Self::SelectionFg => ThemeColorGroup::Terminal,
            Self::Ansi(0..=7) => ThemeColorGroup::AnsiNormal,
            Self::Ansi(_) => ThemeColorGroup::AnsiBright,
        }
    }

    pub const fn contrast_reference_slot(self) -> Option<Self> {
        match self {
            Self::Text
            | Self::TextMuted
            | Self::Accent
            | Self::Success
            | Self::Warning
            | Self::Danger => Some(Self::Bg),
            Self::TermFg | Self::Cursor | Self::Ansi(0..=15) => Some(Self::TermBg),
            Self::CursorText => Some(Self::Cursor),
            Self::SelectionFg => Some(Self::Selection),
            _ => None,
        }
    }
}

fn default_palette_window_opacity() -> f32 {
    0.82
}

fn default_palette_chrome_opacity() -> f32 {
    0.78
}

/// Complete named color palette combining UI chrome tokens, terminal core tokens, and 16 ANSI colors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemePalette {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_light: bool,
    #[serde(default)]
    pub high_contrast: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default = "default_palette_window_opacity")]
    pub default_window_opacity: f32,
    #[serde(default = "default_palette_chrome_opacity")]
    pub default_chrome_opacity: f32,
    pub colors: ThemeColors,
    pub ansi: AnsiPalette,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::core_default()
    }
}

impl ThemePalette {
    /// Clean, neutral dark opaque core palette used whenever `pawsh.themes` is disabled.
    pub fn core_default() -> Self {
        Self {
            id: "pawsh-core-default".to_string(),
            name: "Core Dark".to_string(),
            is_light: false,
            high_contrast: false,
            builtin: true,
            default_window_opacity: 1.0,
            default_chrome_opacity: 1.0,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x14161A),
                surface: RgbColor::from_u32(0x1B1E24),
                elevated: RgbColor::from_u32(0x252932),
                border: RgbColor::from_u32(0x343A46),
                text: RgbColor::from_u32(0xE8ECF2),
                text_muted: RgbColor::from_u32(0x8E97A6),
                accent: RgbColor::from_u32(0x5B9CF6),
                success: RgbColor::from_u32(0x34D399),
                warning: RgbColor::from_u32(0xFBBF24),
                danger: RgbColor::from_u32(0xF87171),
                term_bg: RgbColor::from_u32(0x111317),
                term_fg: RgbColor::from_u32(0xE8ECF2),
                cursor: RgbColor::from_u32(0xE8ECF2),
                cursor_text: RgbColor::from_u32(0x111317),
                selection_bg: RgbColor::from_u32(0x2E476B),
                selection_fg: RgbColor::from_u32(0xF5F7FA),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x1E222A),
                red: RgbColor::from_u32(0xE06C75),
                green: RgbColor::from_u32(0x98C379),
                yellow: RgbColor::from_u32(0xE5C07B),
                blue: RgbColor::from_u32(0x61AFEF),
                magenta: RgbColor::from_u32(0xC678DD),
                cyan: RgbColor::from_u32(0x56B6C2),
                white: RgbColor::from_u32(0xABB2BF),
                bright_black: RgbColor::from_u32(0x5C6370),
                bright_red: RgbColor::from_u32(0xF28B94),
                bright_green: RgbColor::from_u32(0xB5E096),
                bright_yellow: RgbColor::from_u32(0xF3D497),
                bright_blue: RgbColor::from_u32(0x84C4FA),
                bright_magenta: RgbColor::from_u32(0xDA9CF0),
                bright_cyan: RgbColor::from_u32(0x76D4DF),
                bright_white: RgbColor::from_u32(0xF5F7FA),
            },
        }
    }

    /// Clean, neutral light opaque core palette used when following a Light OS appearance
    /// without `pawsh.themes` enabled.
    pub fn core_light_default() -> Self {
        Self {
            id: "pawsh-core-light".to_string(),
            name: "Core Light".to_string(),
            is_light: true,
            high_contrast: false,
            builtin: true,
            default_window_opacity: 1.0,
            default_chrome_opacity: 1.0,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0xF6F7FA),
                surface: RgbColor::from_u32(0xECEFF5),
                elevated: RgbColor::from_u32(0xFFFFFF),
                border: RgbColor::from_u32(0xCFD6E3),
                text: RgbColor::from_u32(0x1B202B),
                text_muted: RgbColor::from_u32(0x5A6475),
                accent: RgbColor::from_u32(0x2563EB),
                success: RgbColor::from_u32(0x059669),
                warning: RgbColor::from_u32(0xD97706),
                danger: RgbColor::from_u32(0xDC2626),
                term_bg: RgbColor::from_u32(0xFAFBFD),
                term_fg: RgbColor::from_u32(0x1B202B),
                cursor: RgbColor::from_u32(0x1B202B),
                cursor_text: RgbColor::from_u32(0xFAFBFD),
                selection_bg: RgbColor::from_u32(0xBFDBFE),
                selection_fg: RgbColor::from_u32(0x0F172A),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x1E222A),
                red: RgbColor::from_u32(0xC93842),
                green: RgbColor::from_u32(0x2B7A3E),
                yellow: RgbColor::from_u32(0x9A6700),
                blue: RgbColor::from_u32(0x1D5EC2),
                magenta: RgbColor::from_u32(0x8A3AB9),
                cyan: RgbColor::from_u32(0x0E7490),
                white: RgbColor::from_u32(0xD0D7DE),
                bright_black: RgbColor::from_u32(0x57606A),
                bright_red: RgbColor::from_u32(0xDF4B55),
                bright_green: RgbColor::from_u32(0x36944D),
                bright_yellow: RgbColor::from_u32(0xB57C0A),
                bright_blue: RgbColor::from_u32(0x2B74E4),
                bright_magenta: RgbColor::from_u32(0xA450D4),
                bright_cyan: RgbColor::from_u32(0x148FB0),
                bright_white: RgbColor::from_u32(0xFFFFFF),
            },
        }
    }

    /// High-contrast dark opaque core fallback palette (WCAG AAA) used when OS High Contrast
    /// is active without `pawsh.themes` enabled.
    pub fn core_high_contrast_dark() -> Self {
        Self {
            id: "pawsh-core-hc-dark".to_string(),
            name: "Core High Contrast Dark".to_string(),
            is_light: false,
            high_contrast: true,
            builtin: true,
            default_window_opacity: 1.0,
            default_chrome_opacity: 1.0,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x000000),
                surface: RgbColor::from_u32(0x0A0A0A),
                elevated: RgbColor::from_u32(0x161616),
                border: RgbColor::from_u32(0xA3BDD9),
                text: RgbColor::from_u32(0xFFFFFF),
                text_muted: RgbColor::from_u32(0xD8E2F0),
                accent: RgbColor::from_u32(0x5CE1FF),
                success: RgbColor::from_u32(0x4ADE80),
                warning: RgbColor::from_u32(0xFFE042),
                danger: RgbColor::from_u32(0xFF7070),
                term_bg: RgbColor::from_u32(0x000000),
                term_fg: RgbColor::from_u32(0xFFFFFF),
                cursor: RgbColor::from_u32(0xFFE042),
                cursor_text: RgbColor::from_u32(0x000000),
                selection_bg: RgbColor::from_u32(0x163FA8),
                selection_fg: RgbColor::from_u32(0xFFFFFF),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x000000),
                red: RgbColor::from_u32(0xFF7070),
                green: RgbColor::from_u32(0x4ADE80),
                yellow: RgbColor::from_u32(0xFFE042),
                blue: RgbColor::from_u32(0x66B3FF),
                magenta: RgbColor::from_u32(0xE892FF),
                cyan: RgbColor::from_u32(0x47F0FF),
                white: RgbColor::from_u32(0xE5E7EB),
                bright_black: RgbColor::from_u32(0x9CA3AF),
                bright_red: RgbColor::from_u32(0xFF9999),
                bright_green: RgbColor::from_u32(0x86EFAC),
                bright_yellow: RgbColor::from_u32(0xFFF08A),
                bright_blue: RgbColor::from_u32(0x99CCFF),
                bright_magenta: RgbColor::from_u32(0xF3B8FF),
                bright_cyan: RgbColor::from_u32(0x8CF7FF),
                bright_white: RgbColor::from_u32(0xFFFFFF),
            },
        }
    }

    /// High-contrast light opaque core fallback palette (WCAG AAA) used when OS High Contrast
    /// light mode is active without `pawsh.themes` enabled.
    pub fn core_high_contrast_light() -> Self {
        Self {
            id: "pawsh-core-hc-light".to_string(),
            name: "Core High Contrast Light".to_string(),
            is_light: true,
            high_contrast: true,
            builtin: true,
            default_window_opacity: 1.0,
            default_chrome_opacity: 1.0,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0xFFFFFF),
                surface: RgbColor::from_u32(0xF4F5F7),
                elevated: RgbColor::from_u32(0xE5E7EB),
                border: RgbColor::from_u32(0x1F2328),
                text: RgbColor::from_u32(0x000000),
                text_muted: RgbColor::from_u32(0x24292F),
                accent: RgbColor::from_u32(0x0044CC),
                success: RgbColor::from_u32(0x006122),
                warning: RgbColor::from_u32(0x784400),
                danger: RgbColor::from_u32(0xB30000),
                term_bg: RgbColor::from_u32(0xFFFFFF),
                term_fg: RgbColor::from_u32(0x000000),
                cursor: RgbColor::from_u32(0x0044CC),
                cursor_text: RgbColor::from_u32(0xFFFFFF),
                selection_bg: RgbColor::from_u32(0x0044CC),
                selection_fg: RgbColor::from_u32(0xFFFFFF),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x000000),
                red: RgbColor::from_u32(0xB30000),
                green: RgbColor::from_u32(0x006122),
                yellow: RgbColor::from_u32(0x784400),
                blue: RgbColor::from_u32(0x0044CC),
                magenta: RgbColor::from_u32(0x7A0099),
                cyan: RgbColor::from_u32(0x005A70),
                white: RgbColor::from_u32(0x4B5563),
                bright_black: RgbColor::from_u32(0x374151),
                bright_red: RgbColor::from_u32(0x990000),
                bright_green: RgbColor::from_u32(0x00521C),
                bright_yellow: RgbColor::from_u32(0x663800),
                bright_blue: RgbColor::from_u32(0x0033A0),
                bright_magenta: RgbColor::from_u32(0x61007A),
                bright_cyan: RgbColor::from_u32(0x004A5E),
                bright_white: RgbColor::from_u32(0x111827),
            },
        }
    }

    /// Returns the Core fallback palette matching `(tone, high_contrast)`.
    pub fn core_default_for(tone: ThemeTone, high_contrast: bool) -> Self {
        match (tone, high_contrast) {
            (ThemeTone::Dark, false) => Self::core_default(),
            (ThemeTone::Light, false) => Self::core_light_default(),
            (ThemeTone::Dark, true) => Self::core_high_contrast_dark(),
            (ThemeTone::Light, true) => Self::core_high_contrast_light(),
        }
    }

    #[inline]
    pub const fn tone(&self) -> ThemeTone {
        ThemeTone::from_is_light(self.is_light)
    }

    #[inline]
    pub const fn is_high_contrast(&self) -> bool {
        self.high_contrast
    }

    pub fn get_color(&self, slot: ThemeColorSlot) -> Option<RgbColor> {
        match slot {
            ThemeColorSlot::Bg => Some(self.colors.bg),
            ThemeColorSlot::Surface => Some(self.colors.surface),
            ThemeColorSlot::Elevated => Some(self.colors.elevated),
            ThemeColorSlot::Border => Some(self.colors.border),
            ThemeColorSlot::Text => Some(self.colors.text),
            ThemeColorSlot::TextMuted => Some(self.colors.text_muted),
            ThemeColorSlot::Accent => Some(self.colors.accent),
            ThemeColorSlot::Success => Some(self.colors.success),
            ThemeColorSlot::Warning => Some(self.colors.warning),
            ThemeColorSlot::Danger => Some(self.colors.danger),
            ThemeColorSlot::TermBg => Some(self.colors.term_bg),
            ThemeColorSlot::TermFg => Some(self.colors.term_fg),
            ThemeColorSlot::Cursor => Some(self.colors.cursor),
            ThemeColorSlot::Selection => Some(self.colors.selection_bg),
            ThemeColorSlot::CursorText => Some(self.colors.cursor_text),
            ThemeColorSlot::SelectionFg => Some(self.colors.selection_fg),
            ThemeColorSlot::Ansi(idx) => self.ansi.get(idx),
        }
    }

    pub fn set_color(&mut self, slot: ThemeColorSlot, color: RgbColor) -> bool {
        match slot {
            ThemeColorSlot::Bg => self.colors.bg = color,
            ThemeColorSlot::Surface => self.colors.surface = color,
            ThemeColorSlot::Elevated => self.colors.elevated = color,
            ThemeColorSlot::Border => self.colors.border = color,
            ThemeColorSlot::Text => self.colors.text = color,
            ThemeColorSlot::TextMuted => self.colors.text_muted = color,
            ThemeColorSlot::Accent => self.colors.accent = color,
            ThemeColorSlot::Success => self.colors.success = color,
            ThemeColorSlot::Warning => self.colors.warning = color,
            ThemeColorSlot::Danger => self.colors.danger = color,
            ThemeColorSlot::TermBg => self.colors.term_bg = color,
            ThemeColorSlot::TermFg => self.colors.term_fg = color,
            ThemeColorSlot::Cursor => self.colors.cursor = color,
            ThemeColorSlot::Selection => self.colors.selection_bg = color,
            ThemeColorSlot::CursorText => self.colors.cursor_text = color,
            ThemeColorSlot::SelectionFg => self.colors.selection_fg = color,
            ThemeColorSlot::Ansi(idx) => return self.ansi.set(idx, color),
        }
        true
    }

    pub fn with_color_override(&self, slot: ThemeColorSlot, color: RgbColor) -> Self {
        let mut next = self.clone();
        next.set_color(slot, color);
        next
    }

    /// Returns this palette with its UI `accent` token replaced by `accent`, gently adapted
    /// for legibility against `self.tone()` via [`adapt_accent_for_tone`].
    ///
    /// Callers requiring an unadapted raw slot override can use [`Self::with_color_override`]
    /// with [`ThemeColorSlot::Accent`].
    pub fn with_accent(mut self, accent: RgbColor) -> Self {
        self.colors.accent = adapt_accent_for_tone(accent, self.tone());
        self
    }

    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.default_window_opacity = clamp_finite(
            self.default_window_opacity,
            default_palette_window_opacity(),
            SurfaceStyle::MIN_WINDOW_OPACITY,
            SurfaceStyle::MAX_OPACITY,
        );
        next.default_chrome_opacity = clamp_finite(
            self.default_chrome_opacity,
            default_palette_chrome_opacity(),
            SurfaceStyle::MIN_CHROME_OPACITY,
            SurfaceStyle::MAX_OPACITY,
        );
        next
    }

    pub fn terminal_contrast_ratio(&self) -> f32 {
        contrast_ratio(self.colors.term_fg, self.colors.term_bg)
    }

    pub fn ui_contrast_ratio(&self) -> f32 {
        contrast_ratio(self.colors.text, self.colors.bg)
    }

    pub fn slot_contrast_ratio(&self, slot: ThemeColorSlot) -> Option<f32> {
        let bg_slot = slot.contrast_reference_slot()?;
        let fg = self.get_color(slot)?;
        let bg = self.get_color(bg_slot)?;
        Some(contrast_ratio(fg, bg))
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err("theme name must not be empty".to_string());
        }
        if !is_valid_theme_id(&self.id) {
            return Err(format!(
                "invalid theme id '{}': must be 1..=64 ASCII alphanumeric, '-' or '_' characters",
                self.id
            ));
        }
        if !self.default_window_opacity.is_finite()
            || !(0.0..=1.0).contains(&self.default_window_opacity)
        {
            return Err(format!(
                "invalid default_window_opacity {}: expected value in 0.0..=1.0",
                self.default_window_opacity
            ));
        }
        if !self.default_chrome_opacity.is_finite()
            || !(0.0..=1.0).contains(&self.default_chrome_opacity)
        {
            return Err(format!(
                "invalid default_chrome_opacity {}: expected value in 0.0..=1.0",
                self.default_chrome_opacity
            ));
        }
        Ok(())
    }

    pub fn visual_eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.is_light == other.is_light
            && self.high_contrast == other.high_contrast
            && (self.default_window_opacity - other.default_window_opacity).abs() < 1e-5
            && (self.default_chrome_opacity - other.default_chrome_opacity).abs() < 1e-5
            && self.colors == other.colors
            && self.ansi == other.ansi
    }
}

/// Minimum WCAG 2.1 relative luminance enforced for OS system accent colors on dark themes.
pub const DARK_ACCENT_LUMINANCE_FLOOR: f32 = 0.16;

/// Maximum WCAG 2.1 relative luminance enforced for OS system accent colors on light themes.
pub const LIGHT_ACCENT_LUMINANCE_CEILING: f32 = 0.42;

/// Gently adapts an OS system accent color for legibility against `tone` while preserving
/// its hue and vibrancy.
///
/// - On [`ThemeTone::Dark`], extreme dark accents below [`DARK_ACCENT_LUMINANCE_FLOOR`] are
///   lifted in HSL lightness until their WCAG relative luminance reaches at least `0.16`.
/// - On [`ThemeTone::Light`], ultra-bright/pastel accents above [`LIGHT_ACCENT_LUMINANCE_CEILING`]
///   are deepened in HSL lightness until their WCAG relative luminance is at most `0.42`.
/// - Well-balanced mid-tone accents already within bounds are returned untouched.
pub fn adapt_accent_for_tone(accent: RgbColor, tone: ThemeTone) -> RgbColor {
    let lum = accent.relative_luminance();
    match tone {
        ThemeTone::Dark => {
            if lum >= DARK_ACCENT_LUMINANCE_FLOOR {
                return accent;
            }
            let (h, s, l) = rgb_to_hsl(accent);
            let mut lo = l.clamp(0.0, 1.0);
            let mut hi = 1.0_f32;
            for _ in 0..20 {
                let mid = f32::midpoint(lo, hi);
                let candidate = hsl_to_rgb(h, s, mid);
                if candidate.relative_luminance() < DARK_ACCENT_LUMINANCE_FLOOR {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            hsl_to_rgb(h, s, hi)
        }
        ThemeTone::Light => {
            if lum <= LIGHT_ACCENT_LUMINANCE_CEILING {
                return accent;
            }
            let (h, s, l) = rgb_to_hsl(accent);
            let mut lo = 0.0_f32;
            let mut hi = l.clamp(0.0, 1.0);
            for _ in 0..20 {
                let mid = f32::midpoint(lo, hi);
                let candidate = hsl_to_rgb(h, s, mid);
                if candidate.relative_luminance() > LIGHT_ACCENT_LUMINANCE_CEILING {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            hsl_to_rgb(h, s, lo)
        }
    }
}

/// Validates that a theme identifier is safe for lookups and `themes/<id>.toml` filenames.
pub fn is_valid_theme_id(id: &str) -> bool {
    if id.is_empty() || id.len() > 64 {
        return false;
    }
    let bytes = id.as_bytes();
    if bytes[0] == b'-' || bytes[0] == b'_' {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
}

/// Converts a display name into a clean, filesystem-safe lowercase theme ID slug.
pub fn slugify_theme_id(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        let normalized = match ch {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => {
                'a'
            }
            'è' | 'é' | 'ê' | 'ë' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
            'ì' | 'í' | 'î' | 'ï' | 'Ì' | 'Í' | 'Î' | 'Ï' => 'i',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => {
                'o'
            }
            'ù' | 'ú' | 'û' | 'ü' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
            'ñ' | 'Ñ' => 'n',
            'ç' | 'Ç' => 'c',
            other => other,
        };
        if normalized.is_ascii_alphanumeric() {
            slug.push(normalized.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.len() > 56 {
        slug.truncate(56);
        while slug.ends_with('-') {
            slug.pop();
        }
    }
    if slug.is_empty() {
        "custom-theme".to_string()
    } else {
        slug
    }
}

use crate::num::clamp_finite;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_default_palette_is_high_contrast_and_valid() {
        let p = ThemePalette::core_default();
        p.validate().unwrap();
        assert!(!p.is_light);
        assert!(p.terminal_contrast_ratio() >= 7.0);
        assert!(p.ui_contrast_ratio() >= 7.0);

        let light = ThemePalette::core_light_default();
        light.validate().unwrap();
        assert!(light.is_light);
        assert!(light.terminal_contrast_ratio() >= 7.0);
        assert!(light.ui_contrast_ratio() >= 7.0);
    }

    #[test]
    fn system_high_contrast_effective_tone_and_core_hc_palettes_meet_wcag_aaa() {
        let inactive = SystemHighContrast::inactive();
        assert!(!inactive.active);
        assert_eq!(inactive.effective_tone(ThemeTone::Dark), ThemeTone::Dark);
        assert_eq!(inactive.effective_tone(ThemeTone::Light), ThemeTone::Light);

        let hc_none = SystemHighContrast::active_with_tone(None);
        assert!(hc_none.active);
        assert_eq!(hc_none.effective_tone(ThemeTone::Light), ThemeTone::Light);

        let hc_dark = SystemHighContrast::active_with_tone(Some(ThemeTone::Dark));
        assert_eq!(hc_dark.effective_tone(ThemeTone::Light), ThemeTone::Dark);

        for p in [
            ThemePalette::core_default_for(ThemeTone::Dark, true),
            ThemePalette::core_default_for(ThemeTone::Light, true),
        ] {
            p.validate().unwrap();
            assert!(p.is_high_contrast());
            assert_eq!(p.default_window_opacity, 1.0);
            assert_eq!(p.default_chrome_opacity, 1.0);
            let c = &p.colors;
            assert!(contrast_ratio(c.text, c.bg) >= 7.0, "{} text", p.id);
            assert!(
                contrast_ratio(c.text_muted, c.bg) >= 7.0,
                "{} text_muted",
                p.id
            );
            assert!(contrast_ratio(c.border, c.bg) >= 7.0, "{} border", p.id);
            assert!(contrast_ratio(c.accent, c.bg) >= 7.0, "{} accent", p.id);
            assert!(contrast_ratio(c.success, c.bg) >= 7.0, "{} success", p.id);
            assert!(contrast_ratio(c.warning, c.bg) >= 7.0, "{} warning", p.id);
            assert!(contrast_ratio(c.danger, c.bg) >= 7.0, "{} danger", p.id);
            assert!(
                contrast_ratio(c.term_fg, c.term_bg) >= 7.0,
                "{} term_fg",
                p.id
            );
            assert!(
                contrast_ratio(c.cursor_text, c.cursor) >= 7.0,
                "{} cursor_text",
                p.id
            );
            assert!(
                contrast_ratio(c.selection_fg, c.selection_bg) >= 7.0,
                "{} selection_fg",
                p.id
            );
            let ansi = p.ansi.as_array();
            for idx in [1usize, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13, 14] {
                assert!(
                    contrast_ratio(ansi[idx], c.term_bg) >= 7.0,
                    "{} ansi[{idx}] contrast {:.2} < 7.0",
                    p.id,
                    contrast_ratio(ansi[idx], c.term_bg)
                );
            }
        }
    }

    #[test]
    fn surface_style_opaque_and_transparent_rules() {
        let opaque = SurfaceStyle::core_opaque();
        assert_eq!(opaque.backdrop_mode, BackdropMode::Opaque);
        assert_eq!(opaque.effective_window_opacity(), 1.0);
        assert_eq!(opaque.effective_chrome_opacity(), 1.0);
        assert!(!opaque.is_low_legibility(false));

        let glass = SurfaceStyle {
            backdrop_mode: BackdropMode::Transparent,
            window_opacity: 0.65,
            chrome_opacity: 0.50,
            ..SurfaceStyle::acrylic_default()
        };
        assert_eq!(glass.effective_window_opacity(), 0.65);
        assert_eq!(glass.effective_chrome_opacity(), 0.72);
    }

    #[test]
    fn adapt_accent_for_tone_leaves_balanced_accents_untouched() {
        let balanced = [
            RgbColor::from_u32(0x0078D4), // Windows default blue
            RgbColor::from_u32(0x007AFF), // macOS Blue
            RgbColor::from_u32(0xFF3B30), // macOS Red
            RgbColor::from_u32(0xAF52DE), // macOS Purple
            RgbColor::from_u32(0xFF2D55), // macOS Pink
            RgbColor::from_u32(0x8E8E93), // macOS Graphite
            RgbColor::from_u32(0x3584E4), // GNOME Blue
        ];
        for color in balanced {
            assert_eq!(
                adapt_accent_for_tone(color, ThemeTone::Dark),
                color,
                "balanced accent {color} should remain untouched on Dark"
            );
            assert_eq!(
                adapt_accent_for_tone(color, ThemeTone::Light),
                color,
                "balanced accent {color} should remain untouched on Light"
            );
        }
    }

    #[test]
    fn adapt_accent_for_tone_lifts_extreme_dark_accents_on_dark_themes() {
        let dark_samples = [
            RgbColor::BLACK,
            RgbColor::from_u32(0x001F54),
            RgbColor::from_u32(0x000080),
            RgbColor::from_u32(0x0000FF),
            RgbColor::from_u32(0x3B0764),
            RgbColor::from_u32(0x1E1B4B),
        ];
        for color in dark_samples {
            let adapted = adapt_accent_for_tone(color, ThemeTone::Dark);
            let lum = adapted.relative_luminance();
            assert!(lum.is_finite(), "luminance must be finite for {color}");
            assert!(
                lum >= DARK_ACCENT_LUMINANCE_FLOOR,
                "expected {color} -> {adapted} luminance {lum:.4} >= {DARK_ACCENT_LUMINANCE_FLOOR}"
            );
            // Extreme dark accents remain untouched on Light themes (already high contrast)
            assert_eq!(adapt_accent_for_tone(color, ThemeTone::Light), color);
        }

        // Hue is preserved when lifting a saturated dark blue
        let navy = RgbColor::from_u32(0x0A2463);
        let lifted = adapt_accent_for_tone(navy, ThemeTone::Dark);
        let (orig_h, orig_s, _) = rgb_to_hsl(navy);
        let (new_h, new_s, _) = rgb_to_hsl(lifted);
        assert!(
            (orig_h - new_h).abs() < 3.0,
            "hue drifted: {orig_h} -> {new_h}"
        );
        assert!(
            (orig_s - new_s).abs() < 0.05,
            "saturation drifted: {orig_s} -> {new_s}"
        );
    }

    #[test]
    fn adapt_accent_for_tone_darkens_bright_and_pastel_accents_on_light_themes() {
        let bright_samples = [
            RgbColor::WHITE,
            RgbColor::from_u32(0xFFCC00), // macOS Yellow
            RgbColor::from_u32(0xFFFF00),
            RgbColor::from_u32(0xA5F3FC), // Pastel Cyan
            RgbColor::from_u32(0xFEF08A), // Pastel Yellow
            RgbColor::from_u32(0xFCE7F3), // Pastel Pink
        ];
        for color in bright_samples {
            let adapted = adapt_accent_for_tone(color, ThemeTone::Light);
            let lum = adapted.relative_luminance();
            assert!(lum.is_finite(), "luminance must be finite for {color}");
            assert!(
                lum <= LIGHT_ACCENT_LUMINANCE_CEILING,
                "expected {color} -> {adapted} luminance {lum:.4} <= {LIGHT_ACCENT_LUMINANCE_CEILING}"
            );
            // Bright accents remain untouched on Dark themes
            assert_eq!(adapt_accent_for_tone(color, ThemeTone::Dark), color);
        }

        // Hue is preserved when darkening bright yellow
        let yellow = RgbColor::from_u32(0xFFCC00);
        let darkened = adapt_accent_for_tone(yellow, ThemeTone::Light);
        let (orig_h, _, _) = rgb_to_hsl(yellow);
        let (new_h, _, _) = rgb_to_hsl(darkened);
        assert!(
            (orig_h - new_h).abs() < 3.0,
            "hue drifted: {orig_h} -> {new_h}"
        );
    }

    #[test]
    fn theme_palette_with_accent_adapts_by_palette_tone_and_preserves_other_slots() {
        let dark_base = ThemePalette::core_default();
        let dark_updated = dark_base.clone().with_accent(RgbColor::from_u32(0x001133));
        assert!(dark_updated.colors.accent.relative_luminance() >= DARK_ACCENT_LUMINANCE_FLOOR);
        assert_eq!(dark_updated.colors.bg, dark_base.colors.bg);
        assert_eq!(dark_updated.colors.term_bg, dark_base.colors.term_bg);

        let light_base = ThemePalette::core_light_default();
        let light_updated = light_base.clone().with_accent(RgbColor::from_u32(0xFFFF88));
        assert!(light_updated.colors.accent.relative_luminance() <= LIGHT_ACCENT_LUMINANCE_CEILING);
        assert_eq!(light_updated.colors.bg, light_base.colors.bg);

        let mid = RgbColor::from_u32(0x007AFF);
        assert_eq!(dark_base.with_accent(mid).colors.accent, mid);
        assert_eq!(light_base.with_accent(mid).colors.accent, mid);
    }

    #[test]
    fn adapt_accent_for_tone_sweep_satisfies_bounds_with_zero_nan_or_overflow() {
        for r in (0u8..=255).step_by(17) {
            for g in (0u8..=255).step_by(17) {
                for b in (0u8..=255).step_by(17) {
                    let c = RgbColor::new(r, g, b);
                    let on_dark = adapt_accent_for_tone(c, ThemeTone::Dark);
                    let dark_lum = on_dark.relative_luminance();
                    assert!(dark_lum.is_finite());
                    assert!(dark_lum >= DARK_ACCENT_LUMINANCE_FLOOR);

                    let on_light = adapt_accent_for_tone(c, ThemeTone::Light);
                    let light_lum = on_light.relative_luminance();
                    assert!(light_lum.is_finite());
                    assert!(light_lum <= LIGHT_ACCENT_LUMINANCE_CEILING);
                }
            }
        }
    }
}
