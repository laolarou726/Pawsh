//! Configuration, shared runtime state, and plugin-private UI messages for `pawsh.window_effects`.

use pawsh_core::{BackdropMode, I18nSnapshot, SurfaceStyle};
use serde::{Deserialize, Serialize};

/// Persisted settings stored under `[plugins.settings."pawsh.window_effects"]`.
///
/// Defaults to Pawsh's signature layered acrylic appearance (`SurfaceStyle::acrylic_default()`).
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
}

impl Default for WindowEffectsConfig {
    fn default() -> Self {
        Self::from_surface_style(&SurfaceStyle::acrylic_default())
    }
}

impl WindowEffectsConfig {
    /// Constructs a [`WindowEffectsConfig`] from a [`SurfaceStyle`].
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

    /// Returns a clamped copy with all numeric bounds sanitized.
    pub fn clamped(&self) -> Self {
        Self::from_surface_style(&self.to_surface_style())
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

/// Formats the concise status-bar backdrop + opacity readout (`82%`, `Glass 82%`, `Opaque`).
pub fn format_backdrop_badge(mode: BackdropMode, window_opacity: f32) -> String {
    let pct = (window_opacity.clamp(0.0, 1.0) * 100.0).round() as u16;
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
    let pct = (window_opacity.clamp(0.0, 1.0) * 100.0).round() as u16;
    let pct_s = pct.to_string();
    match mode {
        BackdropMode::Acrylic => format!("{pct}%"),
        BackdropMode::Transparent => i18n.t_args("window_effects.badge.glass", &[("pct", &pct_s)]),
        BackdropMode::Opaque => i18n.t("window_effects.badge.opaque").into_owned(),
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
    OpenAcrylicSettings,
}
