use pawsh_core::{CursorShape, ProfileId, RgbColor, SshAuthMethod, SshProfile, SshProfileSource};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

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

    /// Returns a clamped copy with all numeric fields kept inside safe UI bounds.
    pub fn clamped(&self) -> Self {
        Self {
            backdrop_mode: self.backdrop_mode,
            window_opacity: self
                .window_opacity
                .clamp(Self::MIN_WINDOW_OPACITY, Self::MAX_OPACITY),
            chrome_opacity: self
                .chrome_opacity
                .clamp(Self::MIN_CHROME_OPACITY, Self::MAX_OPACITY),
            terminal_padding: self.terminal_padding.clamp(0.0, 32.0),
            focus_glow: self.focus_glow,
            dim_unfocused_panes: self.dim_unfocused_panes,
            show_status_bar: self.show_status_bar,
            blur_radius: self.blur_radius.clamp(0.0, 64.0),
        }
    }
}

/// Terminal typography, cursor, and emulation preferences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalSettings {
    pub font_family: String,
    pub font_size: f32,
    pub line_height: f32,
    pub cursor_style: CursorShape,
    pub cursor_blink: bool,
    pub scrollback_lines: usize,
    pub default_shell: Option<String>,
    pub copy_on_select: bool,
    pub visual_bell: bool,
}

impl Default for TerminalSettings {
    fn default() -> Self {
        Self {
            font_family: default_mono_font().to_string(),
            font_size: 13.5,
            line_height: 1.28,
            cursor_style: CursorShape::Block,
            cursor_blink: true,
            scrollback_lines: 10_000,
            default_shell: None,
            copy_on_select: false,
            visual_bell: true,
        }
    }
}

fn default_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Cascadia Mono"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Monospace"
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeColors {
    // UI chrome surface & typography tokens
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

/// Named color theme combining UI chrome tokens, terminal base colors, and 16 ANSI colors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub is_light: bool,
    pub builtin: bool,
    pub default_window_opacity: f32,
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
            keepalive_interval_secs: Some(30),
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
            sidebar_width: 264.0,
            ssh_hosts: Vec::new(),
        }
    }
}
