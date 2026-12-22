//! Configuration, wallpaper & shader descriptors, shared runtime state, and plugin-private UI
//! messages for `pawsh.window_effects`.

use crate::i18n::WindowEffectsKey;
use gpui_kit::SharedString;
use pawsh_core::{BackdropMode, I18nSnapshot, RgbColor, SurfaceStyle};
use pawsh_ui::I18nUiExt;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

pub const MIN_BACKGROUND_OPACITY: f32 = 0.0;
pub const MAX_BACKGROUND_OPACITY: f32 = 1.0;
pub const DEFAULT_BACKGROUND_OPACITY: f32 = 0.35;

pub const MIN_BACKGROUND_BLUR: f32 = 0.0;
pub const MAX_BACKGROUND_BLUR: f32 = 64.0;
pub const DEFAULT_BACKGROUND_BLUR: f32 = 0.0;

pub const DEFAULT_BACKGROUND_TINT_OPACITY: f32 = 0.25;

pub const MIN_SHADER_INTENSITY: f32 = 0.0;
pub const MAX_SHADER_INTENSITY: f32 = 1.0;
pub const DEFAULT_SHADER_INTENSITY: f32 = 0.35;

/// Scaling and alignment strategy for custom background wallpaper images.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackgroundFitMode {
    #[default]
    Cover,
    Contain,
    Fill,
    Tile,
    Center,
}

impl BackgroundFitMode {
    pub const ALL: [Self; 5] = [
        Self::Cover,
        Self::Contain,
        Self::Fill,
        Self::Tile,
        Self::Center,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Cover => 0,
            Self::Contain => 1,
            Self::Fill => 2,
            Self::Tile => 3,
            Self::Center => 4,
        }
    }

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::Cover),
            1 => Some(Self::Contain),
            2 => Some(Self::Fill),
            3 => Some(Self::Tile),
            4 => Some(Self::Center),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Cover => "Cover",
            Self::Contain => "Contain",
            Self::Fill => "Fill",
            Self::Tile => "Tile",
            Self::Center => "Center",
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }

    pub const fn message_key(self) -> WindowEffectsKey {
        match self {
            Self::Cover => WindowEffectsKey::WallpaperFitCover,
            Self::Contain => WindowEffectsKey::WallpaperFitContain,
            Self::Fill => WindowEffectsKey::WallpaperFitFill,
            Self::Tile => WindowEffectsKey::WallpaperFitTile,
            Self::Center => WindowEffectsKey::WallpaperFitCenter,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cover" => Some(Self::Cover),
            "contain" => Some(Self::Contain),
            "fill" | "stretch" => Some(Self::Fill),
            "tile" | "repeat" => Some(Self::Tile),
            "center" => Some(Self::Center),
            _ => None,
        }
    }
}

/// Optional visual post-processing / shader effect presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualShaderPreset {
    #[default]
    None,
    SubtleCrt,
    SoftBloom,
    CursorTrail,
}

impl VisualShaderPreset {
    pub const ALL: [Self; 4] = [
        Self::None,
        Self::SubtleCrt,
        Self::SoftBloom,
        Self::CursorTrail,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::None => 0,
            Self::SubtleCrt => 1,
            Self::SoftBloom => 2,
            Self::CursorTrail => 3,
        }
    }

    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::None),
            1 => Some(Self::SubtleCrt),
            2 => Some(Self::SoftBloom),
            3 => Some(Self::CursorTrail),
            _ => None,
        }
    }

    pub const fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::SubtleCrt => "Subtle CRT",
            Self::SoftBloom => "Soft Bloom",
            Self::CursorTrail => "Cursor Trail",
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }

    pub const fn message_key(self) -> WindowEffectsKey {
        match self {
            Self::None => WindowEffectsKey::ShaderPresetNone,
            Self::SubtleCrt => WindowEffectsKey::ShaderPresetSubtleCrt,
            Self::SoftBloom => WindowEffectsKey::ShaderPresetSoftBloom,
            Self::CursorTrail => WindowEffectsKey::ShaderPresetCursorTrail,
        }
    }

    pub const fn desc_i18n_key(self) -> &'static str {
        self.desc_message_key().key()
    }

    pub const fn desc_message_key(self) -> WindowEffectsKey {
        match self {
            Self::None => WindowEffectsKey::ShaderDescNone,
            Self::SubtleCrt => WindowEffectsKey::ShaderDescSubtleCrt,
            Self::SoftBloom => WindowEffectsKey::ShaderDescSoftBloom,
            Self::CursorTrail => WindowEffectsKey::ShaderDescCursorTrail,
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "none" | "off" => Some(Self::None),
            "subtle_crt" | "crt" => Some(Self::SubtleCrt),
            "soft_bloom" | "bloom" => Some(Self::SoftBloom),
            "cursor_trail" | "trail" => Some(Self::CursorTrail),
            _ => None,
        }
    }
}

/// Decoupled descriptor describing custom background image / wallpaper compositing parameters
/// readable by `pawsh-app` without coupling to plugin internals.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BackgroundImageDescriptor {
    pub path: Option<PathBuf>,
    pub file_exists: bool,
    pub fit: BackgroundFitMode,
    pub opacity: f32,
    pub blur_radius: f32,
    pub tint_rgb: Option<RgbColor>,
    pub tint_hex: Option<String>,
    pub tint_opacity: f32,
    pub enabled: bool,
}

/// Decoupled descriptor describing visual post-processing shader preset parameters readable
/// by `pawsh-app` without coupling to plugin internals.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VisualShaderDescriptor {
    pub preset: VisualShaderPreset,
    pub intensity: f32,
    pub enabled: bool,
    pub scanline_opacity: f32,
    pub vignette_strength: f32,
    pub bloom_radius_px: f32,
    pub bloom_strength: f32,
    pub cursor_trail_decay_ms: u32,
    pub cursor_trail_opacity: f32,
}

/// Complete visual effects snapshot exposed by `pawsh.window_effects` for decoupled consumers.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowEffectsVisualDescriptor {
    pub active: bool,
    pub surface: SurfaceStyle,
    pub background: BackgroundImageDescriptor,
    pub shader: VisualShaderDescriptor,
}

/// Thread-safe read-only service handle registered in [`pawsh_plugin_api::ServiceRegistry`]
/// while `pawsh.window_effects` is active so `pawsh-app` can query wallpaper & shader descriptors
/// with zero compile-time coupling.
#[derive(Clone, Debug)]
pub struct WindowEffectsDescriptorHandle {
    shared: Arc<RwLock<WindowEffectsState>>,
}

impl WindowEffectsDescriptorHandle {
    pub fn new(shared: Arc<RwLock<WindowEffectsState>>) -> Self {
        Self { shared }
    }

    /// Returns the current [`WindowEffectsVisualDescriptor`] snapshot.
    pub fn snapshot(&self) -> WindowEffectsVisualDescriptor {
        self.shared
            .read()
            .map_or_default(|guard| guard.visual_descriptor())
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

/// Normalizes an optional hex tint string (`#RRGGBB` or `#RGB`) into uppercase `#RRGGBB`.
pub fn normalize_tint_hex(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    RgbColor::from_hex(trimmed).ok().map(RgbColor::to_hex)
}

/// Sanitizes an optional background image path (turning empty/whitespace paths into `None`).
pub fn sanitize_image_path(path: Option<&PathBuf>) -> Option<PathBuf> {
    let p = path?;
    let trimmed = p.to_string_lossy().trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Persisted settings stored under `[plugins.settings."pawsh.window_effects"]`.
///
/// Defaults to Pawsh's signature layered acrylic appearance (`SurfaceStyle::acrylic_default()`)
/// with custom wallpaper and visual shaders disabled by default.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowEffectsConfig {
    pub backdrop_mode: BackdropMode,
    pub window_opacity: f32,
    pub chrome_opacity: f32,
    pub terminal_padding: f32,
    pub focus_glow: bool,
    pub dim_unfocused_panes: bool,
    pub blur_radius: f32,
    /// Optional path to a custom terminal wallpaper image (PNG/JPG/WebP).
    pub background_image_path: Option<PathBuf>,
    /// Scaling / alignment mode for the background image.
    pub background_fit: BackgroundFitMode,
    /// Opacity of the background image layer (`0.0..=1.0`).
    pub background_opacity: f32,
    /// Optional Gaussian blur radius applied to the background image (`0.0..=64.0`).
    pub background_blur: f32,
    /// Optional hex color tint layered over the background image (e.g. `"#0B0E14"`).
    pub background_tint: Option<String>,
    /// Opacity of the color tint overlay (`0.0..=1.0`).
    pub background_tint_opacity: f32,
    /// Active visual post-processing / shader preset.
    pub shader_preset: VisualShaderPreset,
    /// Strength of the active shader preset (`0.0..=1.0`).
    pub shader_intensity: f32,
}

impl Default for WindowEffectsConfig {
    fn default() -> Self {
        Self::from_surface_style(&SurfaceStyle::acrylic_default())
    }
}

impl WindowEffectsConfig {
    /// Constructs a [`WindowEffectsConfig`] from a [`SurfaceStyle`] with default wallpaper/shader fields.
    pub fn from_surface_style(style: &SurfaceStyle) -> Self {
        let clamped = style.clamped();
        Self {
            backdrop_mode: clamped.backdrop_mode,
            window_opacity: clamped.window_opacity,
            chrome_opacity: clamped.chrome_opacity,
            terminal_padding: clamped.terminal_padding,
            focus_glow: clamped.focus_glow,
            dim_unfocused_panes: clamped.dim_unfocused_panes,
            blur_radius: clamped.blur_radius,
            background_image_path: None,
            background_fit: BackgroundFitMode::default(),
            background_opacity: DEFAULT_BACKGROUND_OPACITY,
            background_blur: DEFAULT_BACKGROUND_BLUR,
            background_tint: None,
            background_tint_opacity: DEFAULT_BACKGROUND_TINT_OPACITY,
            shader_preset: VisualShaderPreset::default(),
            shader_intensity: DEFAULT_SHADER_INTENSITY,
        }
    }

    /// Converts into a clamped [`SurfaceStyle`] ready for `ResolvedTheme` and OS backdrop calls.
    pub fn to_surface_style(&self) -> SurfaceStyle {
        SurfaceStyle {
            backdrop_mode: self.backdrop_mode,
            window_opacity: self.window_opacity,
            chrome_opacity: self.chrome_opacity,
            terminal_padding: self.terminal_padding,
            focus_glow: self.focus_glow,
            dim_unfocused_panes: self.dim_unfocused_panes,
            blur_radius: self.blur_radius,
        }
        .clamped()
    }

    /// Returns a clamped copy with all numeric bounds, paths, and hex tint values sanitized.
    pub fn clamped(&self) -> Self {
        let surface = self.to_surface_style();
        Self {
            backdrop_mode: surface.backdrop_mode,
            window_opacity: surface.window_opacity,
            chrome_opacity: surface.chrome_opacity,
            terminal_padding: surface.terminal_padding,
            focus_glow: surface.focus_glow,
            dim_unfocused_panes: surface.dim_unfocused_panes,
            blur_radius: surface.blur_radius,
            background_image_path: sanitize_image_path(self.background_image_path.as_ref()),
            background_fit: self.background_fit,
            background_opacity: clamp_finite(
                self.background_opacity,
                DEFAULT_BACKGROUND_OPACITY,
                MIN_BACKGROUND_OPACITY,
                MAX_BACKGROUND_OPACITY,
            ),
            background_blur: clamp_finite(
                self.background_blur,
                DEFAULT_BACKGROUND_BLUR,
                MIN_BACKGROUND_BLUR,
                MAX_BACKGROUND_BLUR,
            ),
            background_tint: normalize_tint_hex(self.background_tint.as_deref()),
            background_tint_opacity: clamp_finite(
                self.background_tint_opacity,
                DEFAULT_BACKGROUND_TINT_OPACITY,
                MIN_BACKGROUND_OPACITY,
                MAX_BACKGROUND_OPACITY,
            ),
            shader_preset: self.shader_preset,
            shader_intensity: clamp_finite(
                self.shader_intensity,
                DEFAULT_SHADER_INTENSITY,
                MIN_SHADER_INTENSITY,
                MAX_SHADER_INTENSITY,
            ),
        }
    }

    /// Builds a decoupled [`BackgroundImageDescriptor`] from this configuration.
    pub fn background_descriptor(&self, active: bool) -> BackgroundImageDescriptor {
        let cfg = self.clamped();
        let file_exists = cfg
            .background_image_path
            .as_ref()
            .is_some_and(|p| p.is_file());
        let tint_rgb = cfg
            .background_tint
            .as_deref()
            .and_then(|hex| RgbColor::from_hex(hex).ok());
        let enabled = active && cfg.background_image_path.is_some() && cfg.background_opacity > 0.0;
        BackgroundImageDescriptor {
            path: cfg.background_image_path,
            file_exists,
            fit: cfg.background_fit,
            opacity: cfg.background_opacity,
            blur_radius: cfg.background_blur,
            tint_rgb,
            tint_hex: cfg.background_tint,
            tint_opacity: cfg.background_tint_opacity,
            enabled,
        }
    }

    /// Builds a decoupled [`VisualShaderDescriptor`] from this configuration.
    pub fn shader_descriptor(&self, active: bool) -> VisualShaderDescriptor {
        let cfg = self.clamped();
        let enabled = active && cfg.shader_preset.is_active() && cfg.shader_intensity > 0.0;
        let intensity = if enabled { cfg.shader_intensity } else { 0.0 };
        let (
            scanline_opacity,
            vignette_strength,
            bloom_radius_px,
            bloom_strength,
            cursor_trail_decay_ms,
            cursor_trail_opacity,
        ) = match (enabled, cfg.shader_preset) {
            (true, VisualShaderPreset::SubtleCrt) => (
                0.04 + intensity * 0.14,
                0.06 + intensity * 0.22,
                0.0,
                0.0,
                0,
                0.0,
            ),
            (true, VisualShaderPreset::SoftBloom) => (
                0.0,
                0.0,
                3.0 + intensity * 13.0,
                0.08 + intensity * 0.34,
                0,
                0.0,
            ),
            (true, VisualShaderPreset::CursorTrail) => {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "intensity is clamped to 0.0..=1.0 so decay_ms is in 70..=260"
                )]
                let decay_ms = (70.0 + intensity.clamp(0.0, 1.0) * 190.0).round() as u32;
                (0.0, 0.0, 0.0, 0.0, decay_ms, 0.15 + intensity * 0.55)
            }
            _ => (0.0, 0.0, 0.0, 0.0, 0, 0.0),
        };

        VisualShaderDescriptor {
            preset: cfg.shader_preset,
            intensity: cfg.shader_intensity,
            enabled,
            scanline_opacity,
            vignette_strength,
            bloom_radius_px,
            bloom_strength,
            cursor_trail_decay_ms,
            cursor_trail_opacity,
        }
    }

    /// Builds the complete [`WindowEffectsVisualDescriptor`] snapshot for `pawsh-app`.
    pub fn visual_descriptor(&self, active: bool) -> WindowEffectsVisualDescriptor {
        let surface = if active {
            self.to_surface_style()
        } else {
            SurfaceStyle::core_opaque()
        };
        WindowEffectsVisualDescriptor {
            active,
            surface,
            background: self.background_descriptor(active),
            shader: self.shader_descriptor(active),
        }
    }

    /// Deserializes from a raw plugin TOML section, inheriting `acrylic_default()` for missing keys.
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let Some(value) = raw else {
            return Self::default();
        };
        match value.clone().try_into::<Self>() {
            Ok(cfg) => cfg.clamped(),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    "invalid pawsh.window_effects config; using acrylic defaults"
                );
                Self::default()
            }
        }
    }

    /// Serializes into a [`toml::Value`] for [`pawsh_plugin_api::HostAction::SavePluginConfig`].
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }
}

/// Parses a CLI `--backdrop` argument into a [`BackdropMode`].
pub fn parse_backdrop_mode(value: &str) -> Option<BackdropMode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "acrylic" | "blur" | "blurred" | "vibrancy" => Some(BackdropMode::Acrylic),
        "transparent" | "glass" => Some(BackdropMode::Transparent),
        "opaque" | "solid" => Some(BackdropMode::Opaque),
        _ => None,
    }
}

/// Converts a clamped `0.0..=1.0` opacity into a rounded integer percentage (`0..=100`).
#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "window_opacity is clamped to 0.0..=1.0 so the rounded percentage is in 0..=100"
)]
fn opacity_percent_u16(window_opacity: f32) -> u16 {
    (window_opacity.clamp(0.0, 1.0) * 100.0).round() as u16
}

/// Formats the concise status-bar backdrop + opacity readout (`82%`, `Glass 82%`, `Opaque`).
pub fn format_backdrop_badge(mode: BackdropMode, window_opacity: f32) -> String {
    let pct = opacity_percent_u16(window_opacity);
    match mode {
        BackdropMode::Acrylic => format!("{pct}%"),
        BackdropMode::Transparent => format!("Glass {pct}%"),
        BackdropMode::Opaque => "Opaque".to_string(),
    }
}

/// Localized status-bar backdrop + opacity readout (`82%`, `Glass 82%` / `玻璃 82%`, `Opaque` / `纯色`).
pub fn format_backdrop_badge_i18n(
    mode: BackdropMode,
    window_opacity: f32,
    i18n: &I18nSnapshot,
) -> String {
    let pct = opacity_percent_u16(window_opacity);
    match mode {
        BackdropMode::Acrylic => format!("{pct}%"),
        BackdropMode::Transparent => i18n.fmt(WindowEffectsKey::badge_glass(pct)),
        BackdropMode::Opaque => i18n.msg(WindowEffectsKey::BadgeOpaque).into_owned(),
    }
}

/// Zero-alloc GPUI [`SharedString`] status-bar backdrop + opacity readout.
pub fn format_backdrop_badge_shared(
    mode: BackdropMode,
    window_opacity: f32,
    i18n: &I18nSnapshot,
) -> SharedString {
    let pct = opacity_percent_u16(window_opacity);
    match mode {
        BackdropMode::Acrylic => SharedString::from(format!("{pct}%")),
        BackdropMode::Transparent => i18n.fmt_shared(WindowEffectsKey::badge_glass(pct)),
        BackdropMode::Opaque => i18n.msg_shared(WindowEffectsKey::BadgeOpaque),
    }
}

/// Shared state synchronized between [`crate::WindowEffectsPlugin`] and [`crate::WindowEffectsUiPlugin`].
#[derive(Clone, Debug, Default)]
pub struct WindowEffectsState {
    pub active: bool,
    pub config: WindowEffectsConfig,
    pub cli_backdrop_override: Option<BackdropMode>,
    pub cli_opacity_override: Option<f32>,
}

impl WindowEffectsState {
    /// Loads persisted config, applies any pending CLI overrides, and activates surface effects.
    pub fn activate_with(&mut self, raw: Option<&toml::Value>) {
        let mut cfg = WindowEffectsConfig::from_toml(raw);
        if let Some(mode) = self.cli_backdrop_override {
            cfg.backdrop_mode = mode;
        }
        if let Some(opacity) = self.cli_opacity_override {
            cfg.window_opacity = opacity;
        }
        self.config = cfg.clamped();
        self.active = true;
    }

    /// Deactivates surface effects so Core restores opaque surfaces.
    pub fn deactivate(&mut self) {
        self.active = false;
    }

    /// Applies `--backdrop` or `--opacity` CLI flag values. Returns `true` if recognized & valid.
    pub fn apply_cli_flag(&mut self, flag: &str, value: Option<&str>) -> bool {
        let Some(raw) = value else {
            return false;
        };
        match flag {
            "--backdrop" => {
                if let Some(mode) = parse_backdrop_mode(raw) {
                    self.cli_backdrop_override = Some(mode);
                    self.config.backdrop_mode = mode;
                    return true;
                }
                false
            }
            "--opacity" => {
                if let Ok(parsed) = raw.trim().parse::<f32>()
                    && parsed.is_finite()
                {
                    let clamped =
                        parsed.clamp(SurfaceStyle::MIN_WINDOW_OPACITY, SurfaceStyle::MAX_OPACITY);
                    self.cli_opacity_override = Some(clamped);
                    self.config.window_opacity = clamped;
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Cycles `Acrylic -> Transparent -> Opaque -> Acrylic` and returns the new mode.
    pub fn cycle_backdrop_mode(&mut self) -> BackdropMode {
        self.config.backdrop_mode = self.config.backdrop_mode.cycle();
        self.config.backdrop_mode
    }

    /// Writes the active plugin's surface styling into `style` when active.
    pub fn decorate_surface(&self, style: &mut SurfaceStyle) {
        if self.active {
            *style = self.config.to_surface_style();
        }
    }

    /// Returns the decoupled visual effects descriptor for `pawsh-app`.
    pub fn visual_descriptor(&self) -> WindowEffectsVisualDescriptor {
        self.config.visual_descriptor(self.active)
    }
}

/// Plugin-private UI messages dispatched via [`pawsh_plugin_api::HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq)]
pub enum WindowEffectsMessage {
    SetBackdropMode(BackdropMode),
    SetWindowOpacity(f32),
    SetChromeOpacity(f32),
    SetBlurRadius(f32),
    SetTerminalPadding(f32),
    SetFocusGlow(bool),
    SetDimUnfocusedPanes(bool),
    SetBackgroundImagePath(Option<PathBuf>),
    SetBackgroundFit(BackgroundFitMode),
    SetBackgroundOpacity(f32),
    SetBackgroundBlur(f32),
    SetBackgroundTint(Option<String>),
    SetBackgroundTintOpacity(f32),
    SetShaderPreset(VisualShaderPreset),
    SetShaderIntensity(f32),
    FocusWallpaperPath(bool),
    SetWallpaperPathSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearWallpaperPath,
    FocusWallpaperTint(bool),
    SetWallpaperTintSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ClearWallpaperTint,
    OpenAcrylicSettings,
}
