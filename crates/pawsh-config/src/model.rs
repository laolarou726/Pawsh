use pawsh_core::color::ColorParseError;
use pawsh_core::{CursorShape, ProfileId, RgbColor, SshAuthMethod, SshProfile, SshProfileSource};
use serde::{Deserialize, Deserializer, Serialize};
use std::path::PathBuf;

/// Cursor rendering style configured in [`TerminalSettings`].
///
/// Type-aliased directly to [`pawsh_core::CursorShape`] so configuration and
/// terminal snapshots share the exact same cursor shape representation.
pub type CursorStyle = CursorShape;

/// Window backdrop compositing mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropMode {
    /// OS-native acrylic / vibrancy blur (`NSVisualEffectView`, Windows Acrylic/Mica, Linux blur).
    #[default]
    Acrylic,
    /// Translucent background without OS backdrop blur.
    Transparent,
    /// Solid opaque window surface.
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

/// Live-adjustable acrylic, vibrancy, and window chrome surface settings.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AcrylicSettings {
    pub backdrop_mode: BackdropMode,
    /// Terminal background opacity (`0.45..=1.00`).
    pub window_opacity: f32,
    /// Frosted glass chrome opacity for titlebar, tabs, sidebar, and status bar (`0.40..=1.00`).
    pub chrome_opacity: f32,
    /// Inner padding around each terminal viewport in logical pixels (`0.0..=32.0`).
    pub terminal_padding: f32,
    /// Whether to render a subtle accent glow ring on the focused split pane.
    pub focus_glow: bool,
    /// Whether to apply a subtle dimming veil over unfocused split panes.
    pub dim_unfocused_panes: bool,
    /// Whether to render the compact `26px` bottom status bar.
    pub show_status_bar: bool,
    /// Preferred blur radius hint for platforms that accept a numeric radius (e.g. Linux/Wayland).
    pub blur_radius: f32,
}

impl Default for AcrylicSettings {
    fn default() -> Self {
        Self {
            backdrop_mode: BackdropMode::Acrylic,
            window_opacity: 0.82,
            chrome_opacity: 0.78,
            terminal_padding: 12.0,
            focus_glow: true,
            dim_unfocused_panes: true,
            show_status_bar: true,
            blur_radius: 24.0,
        }
    }
}

impl AcrylicSettings {
    pub const MIN_WINDOW_OPACITY: f32 = 0.45;
    pub const MIN_CHROME_OPACITY: f32 = 0.40;
    pub const MAX_OPACITY: f32 = 1.0;
    pub const MIN_TERMINAL_PADDING: f32 = 0.0;
    pub const MAX_TERMINAL_PADDING: f32 = 32.0;
    pub const MIN_BLUR_RADIUS: f32 = 0.0;
    pub const MAX_BLUR_RADIUS: f32 = 64.0;
    /// Minimum chrome opacity applied in [`BackdropMode::Transparent`] so unblurred
    /// wallpaper clutter never obscures tabs or sidebar labels.
    pub const TRANSPARENT_CHROME_OPACITY_FLOOR: f32 = 0.72;
    /// Non-blocking legibility caution threshold for dark themes.
    pub const DARK_LEGIBILITY_CAUTION: f32 = 0.58;
    /// Non-blocking legibility caution threshold for light themes.
    pub const LIGHT_LEGIBILITY_CAUTION: f32 = 0.70;

    /// Returns a clamped copy with all numeric fields kept inside safe UI bounds.
    pub fn clamped(&self) -> Self {
        let defaults = Self::default();
        Self {
            backdrop_mode: self.backdrop_mode,
            window_opacity: clamp_finite(
                self.window_opacity,
                defaults.window_opacity,
                Self::MIN_WINDOW_OPACITY,
                Self::MAX_OPACITY,
            ),
            chrome_opacity: clamp_finite(
                self.chrome_opacity,
                defaults.chrome_opacity,
                Self::MIN_CHROME_OPACITY,
                Self::MAX_OPACITY,
            ),
            terminal_padding: clamp_finite(
                self.terminal_padding,
                defaults.terminal_padding,
                Self::MIN_TERMINAL_PADDING,
                Self::MAX_TERMINAL_PADDING,
            ),
            focus_glow: self.focus_glow,
            dim_unfocused_panes: self.dim_unfocused_panes,
            show_status_bar: self.show_status_bar,
            blur_radius: clamp_finite(
                self.blur_radius,
                defaults.blur_radius,
                Self::MIN_BLUR_RADIUS,
                Self::MAX_BLUR_RADIUS,
            ),
        }
    }

    /// Effective window base opacity according to `docs/design-spec.md` §1.1.
    pub fn effective_window_opacity(&self) -> f32 {
        let clamped = self.clamped();
        match clamped.backdrop_mode {
            BackdropMode::Opaque => 1.0,
            BackdropMode::Acrylic | BackdropMode::Transparent => clamped.window_opacity,
        }
    }

    /// Effective primary chrome opacity according to `docs/design-spec.md` §1.1.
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

    /// Returns a copy updated with the given theme's recommended default opacities.
    pub fn with_theme_defaults(&self, theme: &Theme) -> Self {
        let mut next = self.clone();
        next.window_opacity = theme.default_window_opacity;
        next.chrome_opacity = theme.default_chrome_opacity;
        next.clamped()
    }
}

/// Terminal typography, cursor, and emulation preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    /// Primary font family (index `0` of [`Self::font_chain`]).
    pub font_family: String,
    /// Ordered secondary fallback fonts checked after [`Self::font_family`].
    #[serde(default = "default_font_fallbacks")]
    pub font_fallbacks: Vec<String>,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_style: CursorStyle,
    pub cursor_blink: bool,
    pub scrollback_lines: usize,
    pub default_shell: Option<String>,
    pub copy_on_select: bool,
    pub visual_bell: bool,
    pub bold_as_bright: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: default_font_family(),
            font_fallbacks: default_font_fallbacks(),
            font_size: Self::DEFAULT_FONT_SIZE,
            line_height: Self::DEFAULT_LINE_HEIGHT,
            cursor_style: CursorStyle::Block,
            cursor_blink: true,
            scrollback_lines: Self::DEFAULT_SCROLLBACK_LINES,
            default_shell: None,
            copy_on_select: false,
            visual_bell: true,
            bold_as_bright: true,
        }
    }
}

impl TerminalSettings {
    pub const MIN_FONT_SIZE: f32 = 9.0;
    pub const MAX_FONT_SIZE: f32 = 32.0;
    pub const DEFAULT_FONT_SIZE: f32 = 13.5;

    pub const MIN_LINE_HEIGHT: f32 = 1.00;
    pub const MAX_LINE_HEIGHT: f32 = 1.80;
    pub const DEFAULT_LINE_HEIGHT: f32 = 1.28;

    pub const MIN_SCROLLBACK_LINES: usize = 500;
    pub const MAX_SCROLLBACK_LINES: usize = 250_000;
    pub const DEFAULT_SCROLLBACK_LINES: usize = 10_000;

    /// Curated icon / Nerd Font presets for glyph-rich terminal prompts.
    pub const ICON_FONT_PRESETS: &'static [&'static str] = &[
        "Symbols Nerd Font Mono",
        "JetBrainsMono Nerd Font",
        "MesloLGS NF",
        "FiraCode Nerd Font",
        "Hack Nerd Font",
    ];

    /// Curated English / Latin monospace font presets.
    pub const ENGLISH_MONO_PRESETS: &'static [&'static str] = &[
        "JetBrains Mono",
        "SF Mono",
        "Menlo",
        "Fira Code",
        "Cascadia Code",
        "Geist Mono",
        "IBM Plex Mono",
        "Consolas",
    ];

    /// Curated Chinese / CJK fallback font presets.
    pub const CJK_FONT_PRESETS: &'static [&'static str] = &[
        "PingFang SC",
        "Hiragino Sans GB",
        "Sarasa Mono SC",
        "Noto Sans Mono CJK SC",
        "Microsoft YaHei",
        "LXGW WenKai Mono",
    ];

    /// Curated monospace font choices presented in the Terminal settings tab.
    pub const RECOMMENDED_FONTS: &'static [&'static str] = &[
        "JetBrains Mono",
        "SF Mono",
        "Cascadia Mono",
        "Fira Code",
        "Menlo",
        "Consolas",
    ];

    /// Returns the OS-appropriate default primary font family.
    pub fn default_font_family() -> String {
        default_font_family()
    }

    /// Returns the OS-appropriate ordered secondary fallback font chain.
    pub fn default_font_fallbacks() -> Vec<String> {
        default_font_fallbacks()
    }

    /// Returns the ordered, trimmed, case-insensitively deduplicated font priority chain
    /// `[font_family, ...font_fallbacks]`. Always contains at least one font.
    pub fn font_chain(&self) -> Vec<String> {
        let mut raw = Vec::with_capacity(1 + self.font_fallbacks.len());
        raw.push(self.font_family.clone());
        raw.extend(self.font_fallbacks.iter().cloned());
        let cleaned = normalize_font_list(raw);
        if cleaned.is_empty() {
            vec![default_font_family()]
        } else {
            cleaned
        }
    }

    /// Replaces the entire ordered font priority chain (`index 0` becomes `font_family`
    /// and remaining entries become `font_fallbacks`). Empty/duplicate entries are dropped.
    pub fn set_font_chain(&mut self, chain: Vec<String>) {
        let cleaned = normalize_font_list(chain);
        let mut iter = cleaned.into_iter();
        if let Some(primary) = iter.next() {
            self.font_family = primary;
            self.font_fallbacks = iter.collect();
        } else {
            self.font_family = default_font_family();
            self.font_fallbacks.clear();
        }
    }

    /// Appends `family` to the end of the fallback chain if non-empty and not already present.
    /// Returns `true` if added.
    pub fn add_font_fallback(&mut self, family: impl Into<String>) -> bool {
        let trimmed = family.into().trim().to_string();
        if trimmed.is_empty() {
            return false;
        }
        let mut chain = self.font_chain();
        if chain
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&trimmed))
        {
            return false;
        }
        chain.push(trimmed);
        self.set_font_chain(chain);
        true
    }

    /// Inserts `family` at `index` (clamped to `0..=len`) if non-empty and not already present.
    /// Placing an icon font at index `0` makes it highest priority ahead of English/CJK fonts.
    pub fn insert_font_at(&mut self, index: usize, family: impl Into<String>) -> bool {
        let trimmed = family.into().trim().to_string();
        if trimmed.is_empty() {
            return false;
        }
        let mut chain = self.font_chain();
        if chain
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&trimmed))
        {
            return false;
        }
        let pos = index.min(chain.len());
        chain.insert(pos, trimmed);
        self.set_font_chain(chain);
        true
    }

    /// Removes the font at `index` in [`Self::font_chain`]. Never removes the last remaining font.
    /// Returns `true` if an entry was removed.
    pub fn remove_font_at(&mut self, index: usize) -> bool {
        let mut chain = self.font_chain();
        if chain.len() <= 1 || index >= chain.len() {
            return false;
        }
        chain.remove(index);
        self.set_font_chain(chain);
        true
    }

    /// Moves a font from `from` to `to` within [`Self::font_chain`] to adjust fallback priority.
    /// Returns `true` if the chain order changed.
    pub fn move_font(&mut self, from: usize, to: usize) -> bool {
        let mut chain = self.font_chain();
        if from >= chain.len() || to >= chain.len() || from == to {
            return false;
        }
        let item = chain.remove(from);
        chain.insert(to, item);
        self.set_font_chain(chain);
        true
    }

    /// Restores `font_family` and `font_fallbacks` to platform defaults.
    pub fn reset_font_chain(&mut self) {
        self.font_family = default_font_family();
        self.font_fallbacks = default_font_fallbacks();
    }

    /// Returns a clamped copy keeping font size, line height, scrollback, and font chain safe.
    pub fn clamped(&self) -> Self {
        let chain = self.font_chain();
        let mut chain_iter = chain.into_iter();
        let font_family = chain_iter.next().unwrap_or_else(default_font_family);
        let font_fallbacks: Vec<String> = chain_iter.collect();
        let default_shell = self
            .default_shell
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        Self {
            font_family,
            font_fallbacks,
            font_size: clamp_finite(
                self.font_size,
                Self::DEFAULT_FONT_SIZE,
                Self::MIN_FONT_SIZE,
                Self::MAX_FONT_SIZE,
            ),
            line_height: clamp_finite(
                self.line_height,
                Self::DEFAULT_LINE_HEIGHT,
                Self::MIN_LINE_HEIGHT,
                Self::MAX_LINE_HEIGHT,
            ),
            cursor_style: self.cursor_style,
            cursor_blink: self.cursor_blink,
            scrollback_lines: self
                .scrollback_lines
                .clamp(Self::MIN_SCROLLBACK_LINES, Self::MAX_SCROLLBACK_LINES),
            default_shell,
            copy_on_select: self.copy_on_select,
            visual_bell: self.visual_bell,
            bold_as_bright: self.bold_as_bright,
        }
    }
}

/// Platform-appropriate primary monospace font family.
pub fn default_font_family() -> String {
    #[cfg(target_os = "macos")]
    {
        "JetBrains Mono".to_string()
    }
    #[cfg(target_os = "windows")]
    {
        "Cascadia Code".to_string()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "JetBrains Mono".to_string()
    }
}

/// Platform-appropriate ordered secondary fallback font chain covering Nerd/Icon,
/// system monospace, CJK, and color emoji glyphs.
pub fn default_font_fallbacks() -> Vec<String> {
    #[cfg(target_os = "macos")]
    let defaults: &[&str] = &[
        "Symbols Nerd Font Mono",
        "SF Mono",
        "Menlo",
        "PingFang SC",
        "Hiragino Sans GB",
        "Apple Color Emoji",
    ];
    #[cfg(target_os = "windows")]
    let defaults: &[&str] = &[
        "Symbols Nerd Font Mono",
        "Consolas",
        "Microsoft YaHei",
        "Segoe UI Emoji",
    ];
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let defaults: &[&str] = &[
        "Symbols Nerd Font Mono",
        "DejaVu Sans Mono",
        "Noto Sans Mono CJK SC",
        "Noto Color Emoji",
    ];
    defaults.iter().map(|s| (*s).to_string()).collect()
}

fn normalize_font_list(entries: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(entries.len());
    for entry in entries {
        let trimmed = entry.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(trimmed))
        {
            out.push(trimmed.to_string());
        }
    }
    out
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
    /// Constructs an [`AnsiPalette`] from an ordered `[0..16]` array.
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

    /// Returns the 16 ANSI colors as a fixed-size array ordered by index `0..16`.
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

/// Complete UI chrome and terminal base color token set for a [`Theme`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ThemeColors {
    // UI chrome surface & typography tokens (10)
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

    // Terminal core palette tokens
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

/// Visual section grouping for [`ThemeColorSlot`] inside the Colors settings tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeColorGroup {
    Ui,
    Terminal,
    AnsiNormal,
    AnsiBright,
}

/// Addressable color slot covering all 10 UI tokens, 4 primary terminal tokens
/// (plus `CursorText`/`SelectionFg`), and all 16 ANSI colors (`Ansi(0)..=Ansi(15)`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeColorSlot {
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

    // 4 primary Terminal tokens (+ cursor_text / selection_fg)
    TermBg,
    TermFg,
    Cursor,
    Selection,
    CursorText,
    SelectionFg,

    // 16 ANSI palette colors (0..=15)
    Ansi(u8),
}

impl ThemeColorSlot {
    /// All 10 editable UI chrome tokens in display order (`docs/design-spec.md` §3.3).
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

    /// The 4 core terminal tokens shown in the Terminal Core Colors section.
    pub const TERMINAL_SLOTS: [Self; 4] =
        [Self::TermBg, Self::TermFg, Self::Cursor, Self::Selection];

    /// All 16 ANSI palette slots (`0..=15`).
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

    /// All 30 primary color slots (10 UI + 4 terminal + 16 ANSI).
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

    /// Human-readable label for UI display.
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

    /// Canonical schema key name.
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

    /// Returns the UI section group for this slot.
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

    /// Returns the reference background slot used for WCAG contrast checks on text/foreground slots.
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

fn default_theme_window_opacity() -> f32 {
    0.82
}

fn default_theme_chrome_opacity() -> f32 {
    0.78
}

/// Named color theme combining UI chrome tokens, terminal base colors, and 16 ANSI colors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub is_light: bool,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default = "default_theme_window_opacity")]
    pub default_window_opacity: f32,
    #[serde(default = "default_theme_chrome_opacity")]
    pub default_chrome_opacity: f32,
    pub colors: ThemeColors,
    pub ansi: AnsiPalette,
}

impl Theme {
    /// Default built-in `Pawsh Obsidian` theme matching `docs/design-spec.md` §4.1.
    pub fn pawsh_obsidian() -> Self {
        Self {
            id: "pawsh-obsidian".to_string(),
            name: "Pawsh Obsidian".to_string(),
            is_light: false,
            builtin: true,
            default_window_opacity: 0.82,
            default_chrome_opacity: 0.78,
            colors: ThemeColors {
                bg: RgbColor::from_u32(0x0B0E14),
                surface: RgbColor::from_u32(0x111621),
                elevated: RgbColor::from_u32(0x1A2130),
                border: RgbColor::from_u32(0x2A3449),
                text: RgbColor::from_u32(0xE6EDF7),
                text_muted: RgbColor::from_u32(0x8492AA),
                accent: RgbColor::from_u32(0x60A5FA),
                success: RgbColor::from_u32(0x34D399),
                warning: RgbColor::from_u32(0xFBBF24),
                danger: RgbColor::from_u32(0xF87171),
                term_bg: RgbColor::from_u32(0x0B0E14),
                term_fg: RgbColor::from_u32(0xE6EDF7),
                cursor: RgbColor::from_u32(0x60A5FA),
                cursor_text: RgbColor::from_u32(0x0B0E14),
                selection_bg: RgbColor::from_u32(0x263B5E),
                selection_fg: RgbColor::from_u32(0xE6EDF7),
            },
            ansi: AnsiPalette {
                black: RgbColor::from_u32(0x161B26),
                red: RgbColor::from_u32(0xF87171),
                green: RgbColor::from_u32(0x34D399),
                yellow: RgbColor::from_u32(0xFBBF24),
                blue: RgbColor::from_u32(0x60A5FA),
                magenta: RgbColor::from_u32(0xC084FC),
                cyan: RgbColor::from_u32(0x22D3EE),
                white: RgbColor::from_u32(0xCBD5E1),
                bright_black: RgbColor::from_u32(0x4B5972),
                bright_red: RgbColor::from_u32(0xFCA5A5),
                bright_green: RgbColor::from_u32(0x6EE7B7),
                bright_yellow: RgbColor::from_u32(0xFDE68A),
                bright_blue: RgbColor::from_u32(0x93C5FD),
                bright_magenta: RgbColor::from_u32(0xD8B4FE),
                bright_cyan: RgbColor::from_u32(0x67E8F9),
                bright_white: RgbColor::from_u32(0xF8FAFC),
            },
        }
    }

    /// Reads the color assigned to `slot` (`None` only for out-of-range `Ansi(16..)`).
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

    /// Updates `slot` in place. Returns `false` only for out-of-range `Ansi(16..)`.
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

    /// Returns a cloned theme with a single color slot overridden for live UI preview/editing.
    pub fn with_color_override(&self, slot: ThemeColorSlot, color: RgbColor) -> Self {
        let mut next = self.clone();
        next.set_color(slot, color);
        next
    }

    /// Returns a copy with recommended opacities clamped to valid UI ranges.
    pub fn clamped(&self) -> Self {
        let mut next = self.clone();
        next.default_window_opacity = clamp_finite(
            self.default_window_opacity,
            default_theme_window_opacity(),
            AcrylicSettings::MIN_WINDOW_OPACITY,
            AcrylicSettings::MAX_OPACITY,
        );
        next.default_chrome_opacity = clamp_finite(
            self.default_chrome_opacity,
            default_theme_chrome_opacity(),
            AcrylicSettings::MIN_CHROME_OPACITY,
            AcrylicSettings::MAX_OPACITY,
        );
        next
    }

    /// Computes WCAG 2.1 contrast ratio between `term_fg` and `term_bg`.
    pub fn terminal_contrast_ratio(&self) -> f32 {
        contrast_ratio(self.colors.term_fg, self.colors.term_bg)
    }

    /// Computes WCAG 2.1 contrast ratio between primary UI `text` and `bg`.
    pub fn ui_contrast_ratio(&self) -> f32 {
        contrast_ratio(self.colors.text, self.colors.bg)
    }

    /// Computes WCAG 2.1 contrast ratio for `slot` against its natural reference background.
    pub fn slot_contrast_ratio(&self, slot: ThemeColorSlot) -> Option<f32> {
        let bg_slot = slot.contrast_reference_slot()?;
        let fg = self.get_color(slot)?;
        let bg = self.get_color(bg_slot)?;
        Some(contrast_ratio(fg, bg))
    }

    /// Validates theme metadata and opacity bounds.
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

    /// Checks whether two themes have identical visual tokens and metadata (ignoring `builtin`).
    pub fn visual_eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.is_light == other.is_light
            && (self.default_window_opacity - other.default_window_opacity).abs() < 1e-5
            && (self.default_chrome_opacity - other.default_chrome_opacity).abs() < 1e-5
            && self.colors == other.colors
            && self.ansi == other.ansi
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

/// Converts a display name (such as `"Rosé Pine"` or `"My Custom Theme"`) into a
/// clean, filesystem-safe lowercase theme ID slug.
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

/// WCAG 2.1 contrast compliance grade for normal/large text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WcagLevel {
    Fail,
    AaLarge,
    Aa,
    Aaa,
}

impl WcagLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fail => "Fail",
            Self::AaLarge => "AA Large",
            Self::Aa => "AA",
            Self::Aaa => "AAA",
        }
    }
}

/// Parses a `#RRGGBB`, `RRGGBB`, `#RGB`, or `RGB` hex string into [`RgbColor`].
pub fn parse_hex_color(input: &str) -> Result<RgbColor, ColorParseError> {
    RgbColor::from_hex(input)
}

/// Formats an [`RgbColor`] as an uppercase `"#RRGGBB"` hex string.
pub fn format_hex_color(color: RgbColor) -> String {
    color.to_hex()
}

/// Computes the WCAG 2.1 relative luminance (`0.0..=1.0`) for an sRGB color.
pub fn relative_luminance(color: RgbColor) -> f32 {
    color.relative_luminance()
}

/// Computes the WCAG 2.1 contrast ratio (`1.0..=21.0`) between two sRGB colors.
pub fn contrast_ratio(a: RgbColor, b: RgbColor) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (lighter, darker) = if la >= lb { (la, lb) } else { (lb, la) };
    (lighter + 0.05) / (darker + 0.05)
}

/// Classifies a WCAG 2.1 contrast ratio into [`WcagLevel`].
pub fn wcag_contrast_level(ratio: f32) -> WcagLevel {
    if ratio >= 7.0 {
        WcagLevel::Aaa
    } else if ratio >= 4.5 {
        WcagLevel::Aa
    } else if ratio >= 3.0 {
        WcagLevel::AaLarge
    } else {
        WcagLevel::Fail
    }
}

/// Returns `true` if `fg` over `bg` meets WCAG 2.1 AA contrast (`>= 4.5:1`).
pub fn meets_wcag_aa(fg: RgbColor, bg: RgbColor) -> bool {
    contrast_ratio(fg, bg) >= 4.5
}

/// Returns `true` if `fg` over `bg` meets WCAG 2.1 AAA contrast (`>= 7.0:1`).
pub fn meets_wcag_aaa(fg: RgbColor, bg: RgbColor) -> bool {
    contrast_ratio(fg, bg) >= 7.0
}

/// Chooses pure black or pure white — whichever yields higher WCAG contrast against `bg`.
pub fn best_contrast_text(bg: RgbColor) -> RgbColor {
    if contrast_ratio(RgbColor::WHITE, bg) >= contrast_ratio(RgbColor::BLACK, bg) {
        RgbColor::WHITE
    } else {
        RgbColor::BLACK
    }
}

/// Converts an sRGB [`RgbColor`] into `(hue_deg: 0.0..360.0, saturation: 0.0..=1.0, lightness: 0.0..=1.0)`.
pub fn rgb_to_hsl(color: RgbColor) -> (f32, f32, f32) {
    let r = color.r as f32 / 255.0;
    let g = color.g as f32 / 255.0;
    let b = color.b as f32 / 255.0;

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = (max + min) * 0.5;

    if delta <= f32::EPSILON {
        return (0.0, 0.0, l);
    }

    let s = if l > 0.5 {
        delta / (2.0 - max - min)
    } else {
        delta / (max + min)
    };

    let mut h = if (max - r).abs() <= f32::EPSILON {
        ((g - b) / delta) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= f32::EPSILON {
        ((b - r) / delta) + 2.0
    } else {
        ((r - g) / delta) + 4.0
    };
    h *= 60.0;
    if h >= 360.0 {
        h -= 360.0;
    }

    (h, s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

/// Converts `(hue_deg, saturation: 0.0..=1.0, lightness: 0.0..=1.0)` into [`RgbColor`].
pub fn hsl_to_rgb(h: f32, s: f32, l: f32) -> RgbColor {
    let h = if h.is_finite() {
        h.rem_euclid(360.0) / 360.0
    } else {
        0.0
    };
    let s = clamp_finite(s, 0.0, 0.0, 1.0);
    let l = clamp_finite(l, 0.0, 0.0, 1.0);

    if s <= f32::EPSILON {
        let v = (l * 255.0).round() as u8;
        return RgbColor::new(v, v, v);
    }

    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;

    fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            return p + (q - p) * 6.0 * t;
        }
        if t < 0.5 {
            return q;
        }
        if t < 2.0 / 3.0 {
            return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
        }
        p
    }

    let r = (hue_to_rgb(p, q, h + 1.0 / 3.0) * 255.0).round() as u8;
    let g = (hue_to_rgb(p, q, h) * 255.0).round() as u8;
    let b = (hue_to_rgb(p, q, h - 1.0 / 3.0) * 255.0).round() as u8;
    RgbColor::new(r, g, b)
}

/// Persisted SSH host entry stored in Pawsh's config catalog.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SshHostConfig {
    pub id: ProfileId,
    pub name: String,
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub username: String,
    #[serde(default)]
    pub auth: SshAuthMethod,
    #[serde(default)]
    pub identity_file: Option<PathBuf>,
    #[serde(default)]
    pub jump_host: Option<String>,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default = "default_keepalive_secs")]
    pub keepalive_interval_secs: Option<u64>,
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub color_tag: Option<String>,
    #[serde(default)]
    pub startup_command: Option<String>,
    #[serde(default)]
    pub notes: Option<String>,
}

fn default_port() -> u16 {
    22
}

fn default_keepalive_secs() -> Option<u64> {
    Some(30)
}

impl SshHostConfig {
    /// Creates a new saved SSH host configuration with sensible defaults.
    pub fn new(
        name: impl Into<String>,
        host: impl Into<String>,
        username: impl Into<String>,
    ) -> Self {
        Self {
            id: ProfileId::new(),
            name: name.into(),
            host: host.into(),
            port: default_port(),
            username: username.into(),
            auth: SshAuthMethod::Auto,
            identity_file: None,
            jump_host: None,
            forward_agent: false,
            keepalive_interval_secs: default_keepalive_secs(),
            group: None,
            favorite: false,
            tags: Vec::new(),
            color_tag: None,
            startup_command: None,
            notes: None,
        }
    }

    /// Formats `user@host` (or `user@host:port` when `port != 22`).
    pub fn display_address(&self) -> String {
        if self.port == 22 {
            format!("{}@{}", self.username, self.host)
        } else {
            format!("{}@{}:{}", self.username, self.host, self.port)
        }
    }
}

impl From<&SshHostConfig> for SshProfile {
    fn from(cfg: &SshHostConfig) -> Self {
        Self {
            id: cfg.id.clone(),
            name: cfg.name.clone(),
            host: cfg.host.clone(),
            port: cfg.port,
            username: cfg.username.clone(),
            auth: cfg.auth.clone(),
            identity_file: cfg.identity_file.clone(),
            jump_host: cfg.jump_host.clone(),
            forward_agent: cfg.forward_agent,
            keepalive_interval_secs: cfg.keepalive_interval_secs,
            group: cfg.group.clone(),
            favorite: cfg.favorite,
            tags: cfg.tags.clone(),
            color_tag: cfg.color_tag.clone(),
            startup_command: cfg.startup_command.clone(),
            notes: cfg.notes.clone(),
            source: SshProfileSource::UserSaved,
        }
    }
}

impl From<&SshProfile> for SshHostConfig {
    fn from(profile: &SshProfile) -> Self {
        Self {
            id: profile.id.clone(),
            name: profile.name.clone(),
            host: profile.host.clone(),
            port: profile.port,
            username: profile.username.clone(),
            auth: profile.auth.clone(),
            identity_file: profile.identity_file.clone(),
            jump_host: profile.jump_host.clone(),
            forward_agent: profile.forward_agent,
            keepalive_interval_secs: profile.keepalive_interval_secs,
            group: profile.group.clone(),
            favorite: profile.favorite,
            tags: profile.tags.clone(),
            color_tag: profile.color_tag.clone(),
            startup_command: profile.startup_command.clone(),
            notes: profile.notes.clone(),
        }
    }
}

/// Top-level persisted application configuration for Pawsh.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// Active theme identifier matching an entry in [`crate::ThemeRegistry`].
    pub active_theme: String,
    pub acrylic: AcrylicSettings,
    pub terminal: TerminalSettings,
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub ssh_hosts: Vec<SshHostConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            active_theme: "pawsh-obsidian".to_string(),
            acrylic: AcrylicSettings::default(),
            terminal: TerminalSettings::default(),
            sidebar_open: true,
            sidebar_width: Self::DEFAULT_SIDEBAR_WIDTH,
            ssh_hosts: Vec::new(),
        }
    }
}

impl AppConfig {
    pub const MIN_SIDEBAR_WIDTH: f32 = 210.0;
    pub const MAX_SIDEBAR_WIDTH: f32 = 380.0;
    pub const DEFAULT_SIDEBAR_WIDTH: f32 = 264.0;

    /// Returns a clamped copy with all numeric bounds sanitized.
    pub fn clamped(&self) -> Self {
        let active_theme = if self.active_theme.trim().is_empty() {
            "pawsh-obsidian".to_string()
        } else {
            self.active_theme.trim().to_string()
        };
        Self {
            active_theme,
            acrylic: self.acrylic.clamped(),
            terminal: self.terminal.clamped(),
            sidebar_open: self.sidebar_open,
            sidebar_width: clamp_finite(
                self.sidebar_width,
                Self::DEFAULT_SIDEBAR_WIDTH,
                Self::MIN_SIDEBAR_WIDTH,
                Self::MAX_SIDEBAR_WIDTH,
            ),
            ssh_hosts: self.ssh_hosts.clone(),
        }
    }

    /// Inserts or updates a saved SSH host entry by [`ProfileId`].
    pub fn upsert_ssh_host(&mut self, host: SshHostConfig) {
        if let Some(existing) = self.ssh_hosts.iter_mut().find(|h| h.id == host.id) {
            *existing = host;
        } else {
            self.ssh_hosts.push(host);
        }
    }

    /// Removes a saved SSH host by [`ProfileId`]. Returns `true` if removed.
    pub fn remove_ssh_host(&mut self, id: &ProfileId) -> bool {
        let before = self.ssh_hosts.len();
        self.ssh_hosts.retain(|h| &h.id != id);
        self.ssh_hosts.len() != before
    }

    /// Converts all saved SSH hosts into [`SshProfile`] domain records.
    pub fn ssh_profiles(&self) -> Vec<SshProfile> {
        self.ssh_hosts.iter().map(SshProfile::from).collect()
    }
}

#[inline]
fn clamp_finite(value: f32, fallback: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(min, max)
    } else {
        fallback.clamp(min, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_parse_and_format_helpers() {
        let color = parse_hex_color("#60a5fa").unwrap();
        assert_eq!(color, RgbColor::new(0x60, 0xA5, 0xFA));
        assert_eq!(format_hex_color(color), "#60A5FA");
        assert_eq!(parse_hex_color("60A5FA").unwrap(), color);
        assert_eq!(
            parse_hex_color("#0f8").unwrap(),
            RgbColor::new(0x00, 0xFF, 0x88)
        );
        assert!(parse_hex_color("#GGGGGG").is_err());
        assert!(parse_hex_color("#12345").is_err());
        assert!(parse_hex_color("").is_err());
    }

    #[test]
    fn wcag_luminance_and_contrast_helpers() {
        assert!((relative_luminance(RgbColor::BLACK) - 0.0).abs() < 1e-6);
        assert!((relative_luminance(RgbColor::WHITE) - 1.0).abs() < 1e-6);

        let bw = contrast_ratio(RgbColor::WHITE, RgbColor::BLACK);
        assert!((bw - 21.0).abs() < 0.01);
        assert_eq!(wcag_contrast_level(bw), WcagLevel::Aaa);
        assert!(meets_wcag_aa(RgbColor::WHITE, RgbColor::BLACK));
        assert!(meets_wcag_aaa(RgbColor::WHITE, RgbColor::BLACK));

        let same = contrast_ratio(RgbColor::from_u32(0x123456), RgbColor::from_u32(0x123456));
        assert!((same - 1.0).abs() < 1e-5);
        assert_eq!(wcag_contrast_level(same), WcagLevel::Fail);
        assert!(!meets_wcag_aa(
            RgbColor::from_u32(0x123456),
            RgbColor::from_u32(0x123456)
        ));

        assert_eq!(
            best_contrast_text(RgbColor::from_u32(0x0B0E14)),
            RgbColor::WHITE
        );
        assert_eq!(
            best_contrast_text(RgbColor::from_u32(0xEFF1F5)),
            RgbColor::BLACK
        );
    }

    #[test]
    fn rgb_hsl_roundtrip() {
        let samples = [
            RgbColor::BLACK,
            RgbColor::WHITE,
            RgbColor::new(128, 128, 128),
            RgbColor::new(255, 0, 0),
            RgbColor::new(0, 255, 0),
            RgbColor::new(0, 0, 255),
            RgbColor::from_u32(0x60A5FA),
            RgbColor::from_u32(0x8839EF),
            RgbColor::from_u32(0x34D399),
        ];
        for original in samples {
            let (h, s, l) = rgb_to_hsl(original);
            let roundtripped = hsl_to_rgb(h, s, l);
            assert!((original.r as i16 - roundtripped.r as i16).abs() <= 1);
            assert!((original.g as i16 - roundtripped.g as i16).abs() <= 1);
            assert!((original.b as i16 - roundtripped.b as i16).abs() <= 1);
        }
    }

    #[test]
    fn acrylic_settings_clamping_and_effective_opacities() {
        assert_eq!(BackdropMode::Acrylic.cycle(), BackdropMode::Transparent);
        assert_eq!(BackdropMode::Transparent.cycle(), BackdropMode::Opaque);
        assert_eq!(BackdropMode::Opaque.cycle(), BackdropMode::Acrylic);

        let wild = AcrylicSettings {
            backdrop_mode: BackdropMode::Transparent,
            window_opacity: 0.10,
            chrome_opacity: 0.50,
            terminal_padding: 99.0,
            focus_glow: true,
            dim_unfocused_panes: false,
            show_status_bar: true,
            blur_radius: f32::NAN,
        };
        let clamped = wild.clamped();
        assert_eq!(clamped.window_opacity, AcrylicSettings::MIN_WINDOW_OPACITY);
        assert_eq!(clamped.chrome_opacity, 0.50);
        assert_eq!(
            clamped.terminal_padding,
            AcrylicSettings::MAX_TERMINAL_PADDING
        );
        assert_eq!(clamped.blur_radius, AcrylicSettings::default().blur_radius);

        // Transparent mode enforces 0.72 chrome opacity floor.
        assert_eq!(clamped.effective_window_opacity(), 0.45);
        assert_eq!(
            clamped.effective_chrome_opacity(),
            AcrylicSettings::TRANSPARENT_CHROME_OPACITY_FLOOR
        );
        assert!(clamped.is_low_legibility(false));
        assert!(clamped.is_low_legibility(true));

        let opaque = AcrylicSettings {
            backdrop_mode: BackdropMode::Opaque,
            ..clamped
        };
        assert_eq!(opaque.effective_window_opacity(), 1.0);
        assert_eq!(opaque.effective_chrome_opacity(), 1.0);
        assert!(!opaque.is_low_legibility(true));
    }

    #[test]
    fn terminal_settings_clamping_and_cursor_style() {
        let mut settings = TerminalSettings {
            font_family: "   ".to_string(),
            font_fallbacks: Vec::new(),
            font_size: 2.0,
            line_height: 5.0,
            cursor_style: CursorStyle::Beam,
            cursor_blink: false,
            scrollback_lines: 10,
            default_shell: Some("  ".to_string()),
            copy_on_select: true,
            visual_bell: false,
            bold_as_bright: false,
        };
        let clamped = settings.clamped();
        assert_eq!(clamped.font_family, default_font_family());
        assert!(clamped.font_fallbacks.is_empty());
        assert_eq!(clamped.font_size, TerminalSettings::MIN_FONT_SIZE);
        assert_eq!(clamped.line_height, TerminalSettings::MAX_LINE_HEIGHT);
        assert_eq!(
            clamped.scrollback_lines,
            TerminalSettings::MIN_SCROLLBACK_LINES
        );
        assert_eq!(clamped.default_shell, None);
        assert_eq!(clamped.cursor_style, CursorShape::Beam);
        assert!(!clamped.bold_as_bright);

        settings.scrollback_lines = 999_999;
        assert_eq!(
            settings.clamped().scrollback_lines,
            TerminalSettings::MAX_SCROLLBACK_LINES
        );
    }

    #[test]
    fn font_fallback_chain_operations_and_icon_first_ordering() {
        // Platform defaults are non-empty, deduplicated, and preserve clamped identity.
        let defaults = TerminalSettings::default();
        assert_eq!(defaults.clamped(), defaults);
        assert!(!defaults.font_fallbacks.is_empty());
        assert_eq!(
            defaults.font_chain().len(),
            1 + defaults.font_fallbacks.len()
        );
        assert!(TerminalSettings::ICON_FONT_PRESETS.contains(&"Symbols Nerd Font Mono"));
        assert!(TerminalSettings::ENGLISH_MONO_PRESETS.contains(&"JetBrains Mono"));
        assert!(TerminalSettings::CJK_FONT_PRESETS.contains(&"PingFang SC"));

        // Set a chain with Icon font FIRST, then English mono, then Chinese CJK.
        let mut settings = TerminalSettings::default();
        settings.set_font_chain(vec![
            "  Symbols Nerd Font Mono ".to_string(),
            "JetBrains Mono".to_string(),
            "PingFang SC".to_string(),
            "jetbrains mono".to_string(), // case-insensitive duplicate ignored
            "   ".to_string(),            // blank entry ignored
        ]);
        assert_eq!(settings.font_family, "Symbols Nerd Font Mono");
        assert_eq!(
            settings.font_fallbacks,
            vec!["JetBrains Mono".to_string(), "PingFang SC".to_string()]
        );
        assert_eq!(
            settings.font_chain(),
            vec![
                "Symbols Nerd Font Mono".to_string(),
                "JetBrains Mono".to_string(),
                "PingFang SC".to_string(),
            ]
        );

        // Add fallback (rejects blanks & duplicates).
        assert!(!settings.add_font_fallback("   "));
        assert!(!settings.add_font_fallback("PINGFANG SC"));
        assert!(settings.add_font_fallback("Apple Color Emoji"));
        assert_eq!(
            settings.font_chain(),
            vec![
                "Symbols Nerd Font Mono",
                "JetBrains Mono",
                "PingFang SC",
                "Apple Color Emoji",
            ]
        );

        // Move priority Up/Down including swapping across index 0 (font_family).
        assert!(!settings.move_font(0, 0));
        assert!(!settings.move_font(99, 0));
        assert!(settings.move_font(1, 0));
        assert_eq!(settings.font_family, "JetBrains Mono");
        assert_eq!(settings.font_fallbacks[0], "Symbols Nerd Font Mono");

        // Move Icon font back to index 0 ahead of English and CJK.
        assert!(settings.move_font(1, 0));
        assert_eq!(settings.font_family, "Symbols Nerd Font Mono");
        assert_eq!(settings.font_fallbacks[0], "JetBrains Mono");
        assert_eq!(settings.font_fallbacks[1], "PingFang SC");

        // Remove entries down to 1, then verify the last remaining font cannot be removed.
        assert!(settings.remove_font_at(0)); // removes Icon -> promotes JetBrains Mono
        assert_eq!(settings.font_family, "JetBrains Mono");
        assert!(settings.remove_font_at(2)); // removes Apple Color Emoji
        assert!(settings.remove_font_at(1)); // removes PingFang SC
        assert_eq!(settings.font_chain(), vec!["JetBrains Mono"]);
        assert!(!settings.remove_font_at(0)); // never removes the last font
        assert_eq!(settings.font_chain(), vec!["JetBrains Mono"]);

        // Insert Icon font directly back at index 0.
        assert!(settings.insert_font_at(0, "Symbols Nerd Font Mono"));
        assert_eq!(
            settings.font_chain(),
            vec!["Symbols Nerd Font Mono", "JetBrains Mono"]
        );
    }

    #[test]
    fn legacy_toml_without_font_fallbacks_deserializes_with_defaults() {
        let legacy_toml = r#"
active_theme = "tokyo-night"

[terminal]
font_family = "Menlo"
font_size = 14.0
line_height = 1.30
cursor_style = "beam"
cursor_blink = false
scrollback_lines = 20000
"#;
        let parsed: AppConfig = toml::from_str(legacy_toml).unwrap();
        assert_eq!(parsed.terminal.font_family, "Menlo");
        assert_eq!(parsed.terminal.font_fallbacks, default_font_fallbacks());
        assert_eq!(parsed.terminal.cursor_style, CursorStyle::Beam);

        // Clamping preserves "Menlo" at index 0 and removes any duplicate "Menlo" from fallbacks.
        let clamped = parsed.clamped();
        assert_eq!(clamped.terminal.font_family, "Menlo");
        assert!(
            !clamped
                .terminal
                .font_fallbacks
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Menlo"))
        );
        assert!(!clamped.terminal.font_fallbacks.is_empty());

        // Round-trip with custom icon-first chain persists font_fallbacks cleanly.
        let mut custom = clamped;
        custom.terminal.set_font_chain(vec![
            "Symbols Nerd Font Mono".to_string(),
            "SF Mono".to_string(),
            "PingFang SC".to_string(),
        ]);
        let serialized = toml::to_string_pretty(&custom).unwrap();
        let reloaded: AppConfig = toml::from_str(&serialized).unwrap();
        assert_eq!(reloaded.terminal.font_chain(), custom.terminal.font_chain());
        assert_eq!(reloaded.terminal.font_family, "Symbols Nerd Font Mono");
    }

    #[test]
    fn theme_color_slots_cover_all_tokens_and_override_cleanly() {
        assert_eq!(ThemeColorSlot::UI_SLOTS.len(), 10);
        assert_eq!(ThemeColorSlot::TERMINAL_SLOTS.len(), 4);
        assert_eq!(ThemeColorSlot::ANSI_SLOTS.len(), 16);
        assert_eq!(ThemeColorSlot::ALL.len(), 30);

        let base = Theme::pawsh_obsidian();
        let probe = RgbColor::from_u32(0x12AB34);

        for slot in ThemeColorSlot::ALL
            .into_iter()
            .chain([ThemeColorSlot::CursorText, ThemeColorSlot::SelectionFg])
        {
            assert!(base.get_color(slot).is_some());
            let overridden = base.with_color_override(slot, probe);
            assert_eq!(overridden.get_color(slot), Some(probe));
        }

        // Out-of-range ANSI index is safely ignored.
        let mut mutable = base.clone();
        assert_eq!(mutable.get_color(ThemeColorSlot::Ansi(16)), None);
        assert!(!mutable.set_color(ThemeColorSlot::Ansi(16), probe));
        assert_eq!(mutable, base);
    }

    #[test]
    fn app_config_toml_and_json_roundtrip() {
        let mut cfg = AppConfig {
            active_theme: "catppuccin-latte".to_string(),
            acrylic: AcrylicSettings {
                backdrop_mode: BackdropMode::Transparent,
                window_opacity: 0.88,
                chrome_opacity: 0.86,
                terminal_padding: 16.0,
                focus_glow: false,
                dim_unfocused_panes: true,
                show_status_bar: false,
                blur_radius: 18.0,
            },
            terminal: TerminalSettings {
                font_family: "Symbols Nerd Font Mono".to_string(),
                font_fallbacks: vec!["JetBrains Mono".to_string(), "PingFang SC".to_string()],
                font_size: 14.5,
                line_height: 1.32,
                cursor_style: CursorStyle::Underline,
                cursor_blink: false,
                scrollback_lines: 50_000,
                default_shell: Some("/bin/zsh".to_string()),
                copy_on_select: true,
                visual_bell: false,
                bold_as_bright: false,
            },
            sidebar_open: false,
            sidebar_width: 300.0,
            ssh_hosts: Vec::new(),
        };

        let mut host = SshHostConfig::new("prod-api-01", "10.0.1.42", "ubuntu");
        host.port = 2222;
        host.auth = SshAuthMethod::PrivateKey {
            path: PathBuf::from("~/.ssh/id_ed25519"),
            passphrase_protected: true,
        };
        host.identity_file = Some(PathBuf::from("~/.ssh/id_ed25519"));
        host.jump_host = Some("bastion.internal".to_string());
        host.forward_agent = true;
        host.keepalive_interval_secs = Some(45);
        host.group = Some("Production".to_string());
        host.favorite = true;
        host.tags = vec!["prod".to_string(), "api".to_string()];
        host.color_tag = Some("#34D399".to_string());
        host.startup_command = Some("tmux attach || tmux".to_string());
        host.notes = Some("Primary API box".to_string());
        cfg.upsert_ssh_host(host.clone());

        let toml_str = toml::to_string_pretty(&cfg).unwrap();
        let from_toml: AppConfig = toml::from_str(&toml_str).unwrap();
        assert_eq!(from_toml, cfg);

        let json_str = serde_json::to_string_pretty(&cfg).unwrap();
        let from_json: AppConfig = serde_json::from_str(&json_str).unwrap();
        assert_eq!(from_json, cfg);

        // SshHostConfig <-> SshProfile conversion preserves all metadata cleanly.
        let profile = SshProfile::from(&host);
        let back = SshHostConfig::from(&profile);
        assert_eq!(back, host);
        assert_eq!(host.display_address(), "ubuntu@10.0.1.42:2222");
    }

    #[test]
    fn slugify_and_theme_id_validation() {
        assert_eq!(slugify_theme_id("Pawsh Obsidian"), "pawsh-obsidian");
        assert_eq!(slugify_theme_id("Rosé Pine"), "rose-pine");
        assert_eq!(
            slugify_theme_id("  My   Custom (Theme)!! "),
            "my-custom-theme"
        );
        assert_eq!(slugify_theme_id("!!!"), "custom-theme");

        assert!(is_valid_theme_id("pawsh-obsidian"));
        assert!(is_valid_theme_id("custom_01"));
        assert!(!is_valid_theme_id(""));
        assert!(!is_valid_theme_id("../escape"));
        assert!(!is_valid_theme_id("a/b"));
        assert!(!is_valid_theme_id("-leading-dash"));
        assert!(!is_valid_theme_id("has spaces"));
    }
}
