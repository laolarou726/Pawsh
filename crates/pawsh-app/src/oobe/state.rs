//! Zero-plugin-coupled state machine, data bridge, preset bundles, and live theme/locale
//! resolution for the Pawsh Out-of-Box Experience (OOBE) first-run setup wizard.
//!
//! Compiles cleanly under `--no-default-features` with zero mandatory dependencies on any
//! `pawsh-plugin-*` crate, while seamlessly populating built-in themes and compiled plugins
//! when optional Cargo feature flags are enabled.

use crate::oobe::i18n::ensure_oobe_i18n_registered;
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    CursorBlinkStyle, Locale, RgbColor, SurfaceStyle, ThemePalette, ThemeTone, set_global_locale,
};
use pawsh_ui::{IconName, ResolvedTheme};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// The 4 sequential steps of the Pawsh OOBE setup wizard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OobeStep {
    #[default]
    Language,
    ThemeAndColors,
    Plugins,
    Ready,
}

impl OobeStep {
    /// Ordered array of all 4 setup steps.
    pub const ALL: [Self; 4] = [
        Self::Language,
        Self::ThemeAndColors,
        Self::Plugins,
        Self::Ready,
    ];

    /// Zero-based step index (`0..4`).
    #[inline]
    pub const fn index(self) -> usize {
        match self {
            Self::Language => 0,
            Self::ThemeAndColors => 1,
            Self::Plugins => 2,
            Self::Ready => 3,
        }
    }

    /// One-based step number (`1..=4`).
    #[inline]
    pub const fn number(self) -> usize {
        self.index() + 1
    }

    #[inline]
    pub const fn is_first(self) -> bool {
        matches!(self, Self::Language)
    }

    #[inline]
    pub const fn is_last(self) -> bool {
        matches!(self, Self::Ready)
    }

    /// Advances to the next step, or `None` when already on [`Self::Ready`].
    #[inline]
    pub const fn next(self) -> Option<Self> {
        match self {
            Self::Language => Some(Self::ThemeAndColors),
            Self::ThemeAndColors => Some(Self::Plugins),
            Self::Plugins => Some(Self::Ready),
            Self::Ready => None,
        }
    }

    /// Moves to the previous step, or `None` when already on [`Self::Language`].
    #[inline]
    pub const fn prev(self) -> Option<Self> {
        match self {
            Self::Language => None,
            Self::ThemeAndColors => Some(Self::Language),
            Self::Plugins => Some(Self::ThemeAndColors),
            Self::Ready => Some(Self::Plugins),
        }
    }

    pub const fn short_label_key(self) -> &'static str {
        match self {
            Self::Language => "oobe.step.1.short",
            Self::ThemeAndColors => "oobe.step.2.short",
            Self::Plugins => "oobe.step.3.short",
            Self::Ready => "oobe.step.4.short",
        }
    }

    pub const fn title_key(self) -> &'static str {
        match self {
            Self::Language => "oobe.step.1.title",
            Self::ThemeAndColors => "oobe.step.2.title",
            Self::Plugins => "oobe.step.3.title",
            Self::Ready => "oobe.step.4.title",
        }
    }

    pub const fn subtitle_key(self) -> &'static str {
        match self {
            Self::Language => "oobe.step.1.subtitle",
            Self::ThemeAndColors => "oobe.step.2.subtitle",
            Self::Plugins => "oobe.step.3.subtitle",
            Self::Ready => "oobe.step.4.subtitle",
        }
    }
}

/// Appearance mode chosen in Step 2 of the OOBE wizard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OobeAppearanceMode {
    #[default]
    FollowSystem,
    Dark,
    Light,
}

impl OobeAppearanceMode {
    pub const ALL: [Self; 3] = [Self::FollowSystem, Self::Dark, Self::Light];

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::FollowSystem => "oobe.theme.mode.follow_system",
            Self::Dark => "oobe.theme.mode.dark",
            Self::Light => "oobe.theme.mode.light",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::FollowSystem => "follow-system",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

/// Zero-plugin-coupled theme catalog entry displayed in Step 2.
#[derive(Clone, Debug, PartialEq)]
pub struct OobeThemeOption {
    pub id: String,
    pub name: String,
    pub tone: ThemeTone,
    pub palette: ThemePalette,
}

impl OobeThemeOption {
    /// Constructs an [`OobeThemeOption`] directly from a [`ThemePalette`].
    pub fn from_palette(palette: ThemePalette) -> Self {
        Self {
            id: palette.id.clone(),
            name: palette.name.clone(),
            tone: palette.tone(),
            palette,
        }
    }
}

/// Visual category grouping for plugins displayed in Step 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OobePluginCategory {
    Appearance,
    Productivity,
    RemoteSsh,
    Workspace,
}

impl OobePluginCategory {
    pub const ALL: [Self; 4] = [
        Self::Appearance,
        Self::Productivity,
        Self::RemoteSsh,
        Self::Workspace,
    ];

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Appearance => "oobe.plugins.cat.appearance",
            Self::Productivity => "oobe.plugins.cat.productivity",
            Self::RemoteSsh => "oobe.plugins.cat.remote_ssh",
            Self::Workspace => "oobe.plugins.cat.workspace",
        }
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Palette,
            Self::Productivity => IconName::Zap,
            Self::RemoteSsh => IconName::Server,
            Self::Workspace => IconName::Layers,
        }
    }
}

/// Zero-plugin-coupled descriptor for a toggleable plugin shown in Step 3.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OobePluginOption {
    pub id: String,
    pub name_key: String,
    pub desc_key: String,
    pub category: OobePluginCategory,
    pub default_enabled: bool,
    pub recommended: bool,
    /// Optional plugin IDs that this plugin integrates with (e.g. `pawsh.ssh`).
    pub dependencies: Vec<String>,
    /// Optional short localized tag keys describing the plugin's standout capability.
    pub feature_tags: Vec<String>,
}

impl OobePluginOption {
    /// Creates a plugin option with empty dependencies and feature tags.
    pub fn new(
        id: impl Into<String>,
        name_key: impl Into<String>,
        desc_key: impl Into<String>,
        category: OobePluginCategory,
        default_enabled: bool,
        recommended: bool,
    ) -> Self {
        Self {
            id: id.into(),
            name_key: name_key.into(),
            desc_key: desc_key.into(),
            category,
            default_enabled,
            recommended,
            dependencies: Vec::new(),
            feature_tags: Vec::new(),
        }
    }

    /// Attaches optional companion/dependency plugin IDs.
    pub fn with_dependencies<I, S>(mut self, deps: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.dependencies = deps.into_iter().map(Into::into).collect();
        self
    }

    /// Attaches localized feature tag keys.
    pub fn with_feature_tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.feature_tags = tags.into_iter().map(Into::into).collect();
        self
    }

    /// Returns a crisp semantic vector icon for this plugin.
    pub fn icon(&self) -> IconName {
        match self.id.as_str() {
            "pawsh.themes" => IconName::Palette,
            "pawsh.window_effects" | "pawsh.status_bar" => IconName::Layers,
            "pawsh.motion" => IconName::Sparkles,
            "pawsh.highlighter" => IconName::Eye,
            "pawsh.command_palette" => IconName::Search,
            "pawsh.command_blocks" => IconName::Terminal,
            "pawsh.intellisense" => IconName::Command,
            "pawsh.broadcast" | "pawsh.telemetry" => IconName::Zap,
            "pawsh.ssh" => IconName::Server,
            "pawsh.sftp" => IconName::Folder,
            "pawsh.scp" => IconName::Download,
            "pawsh.ssh_tunnels" => IconName::Wifi,
            "pawsh.split_panes" => IconName::SplitHorizontal,
            "pawsh.env_isolation" => IconName::ShieldAlert,
            _ => self.category.icon(),
        }
    }
}

/// One-click plugin preset bundles offered in Step 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OobePresetBundle {
    /// Core visual polish + key productivity plugins without crowding every bar.
    Recommended,
    /// Ultra-clean minimal setup (retains only `pawsh.themes` if available so Step 2's palette applies).
    Minimal,
    /// Enables every compiled plugin (all 16 in default builds).
    FullSuite,
}

impl OobePresetBundle {
    pub const ALL: [Self; 3] = [Self::Recommended, Self::FullSuite, Self::Minimal];

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Recommended => "oobe.plugins.preset.recommended",
            Self::Minimal => "oobe.plugins.preset.minimal",
            Self::FullSuite => "oobe.plugins.preset.full_suite",
        }
    }

    /// Determines whether `plugin` should be enabled under this preset bundle.
    pub fn enables_plugin(self, plugin: &OobePluginOption) -> bool {
        match self {
            Self::Recommended => plugin.recommended,
            Self::Minimal => plugin.id == "pawsh.themes",
            Self::FullSuite => true,
        }
    }
}

/// Curated accent color swatch offered in Step 2's color customization strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OobeColorSwatch {
    pub slug: &'static str,
    pub label_key: &'static str,
    /// `None` resets the override back to the active theme palette's default color.
    pub color: Option<RgbColor>,
}

/// Curated accent swatches (`Default`, `Sky`, `Indigo`, `Violet`, `Emerald`, `Amber`, `Rose`, `Cyan`).
pub const OOBE_ACCENT_SWATCHES: [OobeColorSwatch; 8] = [
    OobeColorSwatch {
        slug: "default",
        label_key: "oobe.theme.accent.default",
        color: None,
    },
    OobeColorSwatch {
        slug: "sky",
        label_key: "oobe.theme.accent.sky",
        color: Some(RgbColor::from_u32(0x38BDF8)),
    },
    OobeColorSwatch {
        slug: "indigo",
        label_key: "oobe.theme.accent.indigo",
        color: Some(RgbColor::from_u32(0x6366F1)),
    },
    OobeColorSwatch {
        slug: "violet",
        label_key: "oobe.theme.accent.violet",
        color: Some(RgbColor::from_u32(0xA855F7)),
    },
    OobeColorSwatch {
        slug: "emerald",
        label_key: "oobe.theme.accent.emerald",
        color: Some(RgbColor::from_u32(0x10B981)),
    },
    OobeColorSwatch {
        slug: "amber",
        label_key: "oobe.theme.accent.amber",
        color: Some(RgbColor::from_u32(0xF59E0B)),
    },
    OobeColorSwatch {
        slug: "rose",
        label_key: "oobe.theme.accent.rose",
        color: Some(RgbColor::from_u32(0xF43F5E)),
    },
    OobeColorSwatch {
        slug: "cyan",
        label_key: "oobe.theme.accent.cyan",
        color: Some(RgbColor::from_u32(0x06B6D4)),
    },
];

/// Curated terminal background tint presets for Step 2.
pub const OOBE_BG_PRESETS: [OobeColorSwatch; 5] = [
    OobeColorSwatch {
        slug: "default",
        label_key: "oobe.theme.bg.default",
        color: None,
    },
    OobeColorSwatch {
        slug: "obsidian",
        label_key: "oobe.theme.bg.obsidian",
        color: Some(RgbColor::from_u32(0x090B10)),
    },
    OobeColorSwatch {
        slug: "slate",
        label_key: "oobe.theme.bg.slate",
        color: Some(RgbColor::from_u32(0x0F172A)),
    },
    OobeColorSwatch {
        slug: "charcoal",
        label_key: "oobe.theme.bg.charcoal",
        color: Some(RgbColor::from_u32(0x1C1917)),
    },
    OobeColorSwatch {
        slug: "snow",
        label_key: "oobe.theme.bg.snow",
        color: Some(RgbColor::from_u32(0xFAFBFD)),
    },
];

/// Curated cursor color tint presets for Step 2.
pub const OOBE_CURSOR_PRESETS: [OobeColorSwatch; 5] = [
    OobeColorSwatch {
        slug: "default",
        label_key: "oobe.theme.cursor.default",
        color: None,
    },
    OobeColorSwatch {
        slug: "cyan",
        label_key: "oobe.theme.cursor.cyan",
        color: Some(RgbColor::from_u32(0x22D3EE)),
    },
    OobeColorSwatch {
        slug: "mint",
        label_key: "oobe.theme.cursor.mint",
        color: Some(RgbColor::from_u32(0x34D399)),
    },
    OobeColorSwatch {
        slug: "amber",
        label_key: "oobe.theme.cursor.amber",
        color: Some(RgbColor::from_u32(0xFBBF24)),
    },
    OobeColorSwatch {
        slug: "coral",
        label_key: "oobe.theme.cursor.coral",
        color: Some(RgbColor::from_u32(0xFB7185)),
    },
];

/// Final setup payload emitted to the caller when the user finishes or skips OOBE.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OobeResult {
    /// Selected UI language (`None` = follow OS locale).
    pub locale: Option<Locale>,
    /// Selected appearance mode (`FollowSystem`, `Dark`, or `Light`).
    pub appearance_mode: OobeAppearanceMode,
    /// `true` when `appearance_mode == OobeAppearanceMode::FollowSystem`.
    pub follow_system_theme: bool,
    /// Primary active theme ID (matches `dark_theme_id` in Dark mode, `light_theme_id` in Light mode).
    pub active_theme_id: String,
    /// Preferred Dark theme ID (used in Dark mode and when Follow-System detects Dark OS).
    pub dark_theme_id: String,
    /// Preferred Light theme ID (used in Light mode and when Follow-System detects Light OS).
    pub light_theme_id: String,
    /// `true` when the user opted into following the live OS system accent color.
    pub use_system_accent: bool,
    /// Optional custom accent color override applied over the chosen palette.
    pub accent_override: Option<RgbColor>,
    /// Optional custom terminal background color override applied over the chosen palette.
    pub bg_override: Option<RgbColor>,
    /// Optional custom cursor color override applied over the chosen palette.
    pub cursor_color_override: Option<RgbColor>,
    /// Selected terminal cursor animation style.
    pub cursor_blink_style: CursorBlinkStyle,
    /// Explicit per-plugin enable/disable map for all presented plugins.
    pub enabled_plugins: HashMap<String, bool>,
    /// `true` if the user clicked "Skip Setup" / "Skip" rather than "Launch Pawsh".
    pub skipped: bool,
}

impl OobeResult {
    /// Returns `true` if any color override (accent, terminal background, or cursor) was chosen.
    #[inline]
    pub const fn has_color_overrides(&self) -> bool {
        (!self.use_system_accent && self.accent_override.is_some())
            || self.bg_override.is_some()
            || self.cursor_color_override.is_some()
    }

    /// Applies any selected color overrides onto `palette` cleanly.
    pub fn apply_overrides_to_palette(&self, palette: &ThemePalette) -> ThemePalette {
        let accent_override = if self.use_system_accent {
            None
        } else {
            self.accent_override
        };
        apply_color_overrides(
            palette,
            accent_override,
            self.bg_override,
            self.cursor_color_override,
        )
    }

    /// Applies this OOBE result directly onto [`AppConfig`] with zero plugin-crate coupling.
    ///
    /// - Always sets `config.ui.oobe_completed = true`.
    /// - When `!self.skipped`, writes locale, cursor blink style, `[plugins.enabled]`,
    ///   and `[plugins.settings."pawsh.themes"]`.
    pub fn apply_to_app_config(&self, config: &mut AppConfig) {
        config.ui.oobe_completed = true;
        if self.skipped {
            return;
        }

        config.ui.locale = self.locale;
        config
            .terminal
            .set_cursor_blink_style(self.cursor_blink_style);

        for (plugin_id, &enabled) in &self.enabled_plugins {
            config.plugins.set_enabled(plugin_id.clone(), enabled);
        }

        let mut themes_table = config
            .plugins
            .raw_settings("pawsh.themes")
            .and_then(toml::Value::as_table)
            .cloned()
            .unwrap_or_default();
        themes_table.insert(
            "active_theme".to_string(),
            toml::Value::String(self.active_theme_id.clone()),
        );
        themes_table.insert(
            "follow_system".to_string(),
            toml::Value::Boolean(self.follow_system_theme),
        );
        themes_table.insert(
            "dark_theme_id".to_string(),
            toml::Value::String(self.dark_theme_id.clone()),
        );
        themes_table.insert(
            "light_theme_id".to_string(),
            toml::Value::String(self.light_theme_id.clone()),
        );
        themes_table.insert(
            "use_system_accent".to_string(),
            toml::Value::Boolean(self.use_system_accent),
        );
        config
            .plugins
            .set_raw("pawsh.themes", toml::Value::Table(themes_table));
    }

    /// Persists any custom accent / terminal background / cursor color overrides to
    /// `<config_root>/themes/<theme_id>.toml` so `pawsh.themes` automatically loads them.
    pub fn persist_color_overrides(
        &self,
        config_root: &Path,
        available_themes: &[OobeThemeOption],
    ) {
        if self.skipped || !self.has_color_overrides() {
            return;
        }
        let target_ids: Vec<&str> = if self.follow_system_theme {
            if self.dark_theme_id == self.light_theme_id {
                vec![self.dark_theme_id.as_str()]
            } else {
                vec![self.dark_theme_id.as_str(), self.light_theme_id.as_str()]
            }
        } else {
            vec![self.active_theme_id.as_str()]
        };

        let themes_dir = config_root.join("themes");
        for target_id in target_ids {
            let Some(opt) = available_themes.iter().find(|t| t.id == target_id) else {
                continue;
            };
            let mut customized = self.apply_overrides_to_palette(&opt.palette);
            customized.builtin = false;
            match toml::to_string_pretty(&customized) {
                Ok(serialized) => {
                    let target_path = themes_dir.join(format!("{}.toml", customized.id));
                    if let Err(err) =
                        ConfigStore::atomic_write_file(&target_path, serialized.as_bytes())
                    {
                        tracing::warn!(
                            ?err,
                            path = %target_path.display(),
                            "failed to write OOBE customized theme palette"
                        );
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        ?err,
                        theme_id = target_id,
                        "failed to serialize OOBE customized theme palette"
                    );
                }
            }
        }
    }
}

/// Applies optional accent, terminal background, and cursor overrides to a [`ThemePalette`].
pub fn apply_color_overrides(
    base: &ThemePalette,
    accent_override: Option<RgbColor>,
    bg_override: Option<RgbColor>,
    cursor_color_override: Option<RgbColor>,
) -> ThemePalette {
    let mut palette = base.clone();
    if let Some(accent) = accent_override {
        palette.colors.accent = accent;
    }
    if let Some(bg) = bg_override {
        palette.colors.term_bg = bg;
    }
    if let Some(cursor) = cursor_color_override {
        palette.colors.cursor = cursor;
        palette.colors.cursor_text = pawsh_core::best_contrast_text(cursor);
    }
    palette
}

/// Returns the default available theme options for the OOBE wizard.
///
/// Populates all 10 curated palettes from `pawsh-plugin-themes` when the `plugin-themes`
/// Cargo feature is enabled, or falls back cleanly to Core's built-in Dark & Light palettes
/// under `--no-default-features`.
pub fn default_theme_options() -> Vec<OobeThemeOption> {
    #[cfg(feature = "plugin-themes")]
    {
        pawsh_plugin_themes::all_builtins()
            .into_iter()
            .map(OobeThemeOption::from_palette)
            .collect()
    }
    #[cfg(not(feature = "plugin-themes"))]
    {
        vec![
            OobeThemeOption::from_palette(ThemePalette::core_default()),
            OobeThemeOption::from_palette(ThemePalette::core_light_default()),
        ]
    }
}

/// Returns the complete 16-plugin catalog metadata (zero compile-time coupling to plugin crates).
pub fn full_catalog_plugin_options() -> Vec<OobePluginOption> {
    vec![
        // Appearance (4)
        OobePluginOption::new(
            "pawsh.themes",
            "oobe.plugin.themes.name",
            "oobe.plugin.themes.desc",
            OobePluginCategory::Appearance,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.themes"]),
        OobePluginOption::new(
            "pawsh.window_effects",
            "oobe.plugin.window_effects.name",
            "oobe.plugin.window_effects.desc",
            OobePluginCategory::Appearance,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.acrylic"]),
        OobePluginOption::new(
            "pawsh.motion",
            "oobe.plugin.motion.name",
            "oobe.plugin.motion.desc",
            OobePluginCategory::Appearance,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.motion"]),
        OobePluginOption::new(
            "pawsh.highlighter",
            "oobe.plugin.highlighter.name",
            "oobe.plugin.highlighter.desc",
            OobePluginCategory::Appearance,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.regex"]),
        // Productivity (4)
        OobePluginOption::new(
            "pawsh.command_palette",
            "oobe.plugin.command_palette.name",
            "oobe.plugin.command_palette.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.quick_actions"]),
        OobePluginOption::new(
            "pawsh.command_blocks",
            "oobe.plugin.command_blocks.name",
            "oobe.plugin.command_blocks.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.shell_blocks"]),
        OobePluginOption::new(
            "pawsh.intellisense",
            "oobe.plugin.intellisense.name",
            "oobe.plugin.intellisense.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.autocomplete"]),
        OobePluginOption::new(
            "pawsh.broadcast",
            "oobe.plugin.broadcast.name",
            "oobe.plugin.broadcast.desc",
            OobePluginCategory::Productivity,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.multi_pane"]),
        // Remote & SSH (4)
        OobePluginOption::new(
            "pawsh.ssh",
            "oobe.plugin.ssh.name",
            "oobe.plugin.ssh.desc",
            OobePluginCategory::RemoteSsh,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.ssh_core"]),
        OobePluginOption::new(
            "pawsh.sftp",
            "oobe.plugin.sftp.name",
            "oobe.plugin.sftp.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_dependencies(["pawsh.ssh"])
        .with_feature_tags(["oobe.tag.file_transfer"]),
        OobePluginOption::new(
            "pawsh.scp",
            "oobe.plugin.scp.name",
            "oobe.plugin.scp.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_dependencies(["pawsh.ssh", "pawsh.status_bar"])
        .with_feature_tags(["oobe.tag.drag_drop"]),
        OobePluginOption::new(
            "pawsh.ssh_tunnels",
            "oobe.plugin.ssh_tunnels.name",
            "oobe.plugin.ssh_tunnels.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_dependencies(["pawsh.ssh", "pawsh.status_bar"])
        .with_feature_tags(["oobe.tag.port_forward"]),
        // Workspace (4)
        OobePluginOption::new(
            "pawsh.split_panes",
            "oobe.plugin.split_panes.name",
            "oobe.plugin.split_panes.desc",
            OobePluginCategory::Workspace,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.splits"]),
        OobePluginOption::new(
            "pawsh.status_bar",
            "oobe.plugin.status_bar.name",
            "oobe.plugin.status_bar.desc",
            OobePluginCategory::Workspace,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.status_bar"]),
        OobePluginOption::new(
            "pawsh.telemetry",
            "oobe.plugin.telemetry.name",
            "oobe.plugin.telemetry.desc",
            OobePluginCategory::Workspace,
            true,
            false,
        )
        .with_dependencies(["pawsh.ssh", "pawsh.status_bar"])
        .with_feature_tags(["oobe.tag.metrics"]),
        OobePluginOption::new(
            "pawsh.env_isolation",
            "oobe.plugin.env_isolation.name",
            "oobe.plugin.env_isolation.desc",
            OobePluginCategory::Workspace,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.prod_safety"]),
    ]
}

/// Returns only the plugins compiled into the current `pawsh-app` build via Cargo features.
///
/// Under `--no-default-features`, this returns an empty list so Step 3 cleanly displays
/// Pure Core Mode.
pub fn compiled_plugin_options() -> Vec<OobePluginOption> {
    full_catalog_plugin_options()
        .into_iter()
        .filter(|opt| is_plugin_compiled(&opt.id))
        .collect()
}

#[allow(clippy::match_like_matches_macro)]
fn is_plugin_compiled(plugin_id: &str) -> bool {
    match plugin_id {
        "pawsh.themes" => cfg!(feature = "plugin-themes"),
        "pawsh.window_effects" => cfg!(feature = "plugin-window-effects"),
        "pawsh.motion" => cfg!(feature = "plugin-motion"),
        "pawsh.highlighter" => cfg!(feature = "plugin-highlighter"),
        "pawsh.command_palette" => cfg!(feature = "plugin-command-palette"),
        "pawsh.command_blocks" => cfg!(feature = "plugin-command-blocks"),
        "pawsh.intellisense" => cfg!(feature = "plugin-intellisense"),
        "pawsh.broadcast" => cfg!(feature = "plugin-broadcast"),
        "pawsh.ssh" => cfg!(feature = "plugin-ssh"),
        "pawsh.sftp" => cfg!(feature = "plugin-sftp"),
        "pawsh.scp" => cfg!(feature = "plugin-scp"),
        "pawsh.ssh_tunnels" => cfg!(feature = "plugin-ssh-tunnels"),
        "pawsh.split_panes" => cfg!(feature = "plugin-split-panes"),
        "pawsh.status_bar" => cfg!(feature = "plugin-status-bar"),
        "pawsh.telemetry" => cfg!(feature = "plugin-telemetry"),
        "pawsh.env_isolation" => cfg!(feature = "plugin-env-isolation"),
        _ => true,
    }
}

/// Maps a known plugin dependency ID to its short localized i18n key.
pub fn dependency_label_key(plugin_id: &str) -> &'static str {
    if plugin_id == "pawsh.status_bar" {
        "oobe.dep.status_bar"
    } else {
        "oobe.dep.ssh"
    }
}

/// Initialization parameters passed when launching the OOBE setup window.
#[derive(Clone, Debug)]
pub struct OobeLaunchConfig {
    /// Initial locale selection (`None` = Follow System).
    pub initial_locale: Option<Locale>,
    /// Initial OS appearance tone observed from the window.
    pub system_tone: ThemeTone,
    /// Detected OS system accent color (when available on the host OS).
    pub system_accent: Option<RgbColor>,
    /// Pre-loaded `[plugins.settings."pawsh.themes"].use_system_accent` flag.
    pub initial_use_system_accent: bool,
    /// Optional explicit theme catalog; defaults to [`default_theme_options`] when empty.
    pub themes: Vec<OobeThemeOption>,
    /// Optional explicit plugin catalog; defaults to [`compiled_plugin_options`] when `None`.
    pub plugins: Option<Vec<OobePluginOption>>,
    /// Initial cursor blink style (pre-populated from existing `AppConfig` if re-running OOBE).
    pub initial_cursor_blink_style: CursorBlinkStyle,
}

impl Default for OobeLaunchConfig {
    fn default() -> Self {
        Self {
            initial_locale: None,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            initial_use_system_accent: false,
            themes: default_theme_options(),
            plugins: None,
            initial_cursor_blink_style: CursorBlinkStyle::StepBlink,
        }
    }
}

impl OobeLaunchConfig {
    /// Constructs launch configuration seeded from an existing [`AppConfig`] and OS tone.
    pub fn from_app_config(config: &AppConfig, system_tone: ThemeTone) -> Self {
        let initial_use_system_accent = config
            .plugins
            .raw_settings("pawsh.themes")
            .and_then(|v| v.get("use_system_accent"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        Self {
            initial_locale: config.ui.locale,
            system_tone,
            system_accent: pawsh_ui::detect_system_accent(),
            initial_use_system_accent,
            themes: default_theme_options(),
            plugins: None,
            initial_cursor_blink_style: config.terminal.cursor_blink_style,
        }
    }
}

/// Complete mutable state driving the 4-step Pawsh OOBE setup wizard.
#[derive(Clone, Debug)]
pub struct OobeState {
    pub step: OobeStep,
    pub locale: Option<Locale>,
    pub appearance_mode: OobeAppearanceMode,
    pub system_tone: ThemeTone,
    pub system_accent: Option<RgbColor>,
    /// In `FollowSystem` mode, lets the user toggle live preview between their Dark and Light pair.
    pub follow_preview_tone: Option<ThemeTone>,
    pub themes: Vec<OobeThemeOption>,
    pub dark_theme_id: String,
    pub light_theme_id: String,
    pub use_system_accent: bool,
    pub accent_override: Option<RgbColor>,
    pub bg_override: Option<RgbColor>,
    pub cursor_color_override: Option<RgbColor>,
    pub cursor_blink_style: CursorBlinkStyle,
    pub plugins: Vec<OobePluginOption>,
    pub enabled_plugins: HashMap<String, bool>,
}

impl OobeState {
    /// Initializes wizard state from [`OobeLaunchConfig`], defaulting plugins to
    /// [`OobePresetBundle::Recommended`].
    pub fn new(config: OobeLaunchConfig) -> Self {
        ensure_oobe_i18n_registered();

        let themes = if config.themes.is_empty() {
            default_theme_options()
        } else {
            config.themes
        };
        let dark_theme_id = themes
            .iter()
            .find(|t| t.tone == ThemeTone::Dark)
            .or_else(|| themes.first())
            .map_or_else(|| ThemePalette::core_default().id, |t| t.id.clone());
        let light_theme_id = themes
            .iter()
            .find(|t| t.tone == ThemeTone::Light)
            .or_else(|| themes.first())
            .map_or_else(|| ThemePalette::core_light_default().id, |t| t.id.clone());

        let plugins = config.plugins.unwrap_or_else(compiled_plugin_options);

        let mut state = Self {
            step: OobeStep::Language,
            locale: config.initial_locale,
            appearance_mode: OobeAppearanceMode::FollowSystem,
            system_tone: config.system_tone,
            system_accent: config.system_accent,
            follow_preview_tone: None,
            themes,
            dark_theme_id,
            light_theme_id,
            use_system_accent: config.initial_use_system_accent,
            accent_override: None,
            bg_override: None,
            cursor_color_override: None,
            cursor_blink_style: config.initial_cursor_blink_style,
            plugins,
            enabled_plugins: HashMap::new(),
        };
        state.apply_preset(OobePresetBundle::Recommended);
        state
    }

    /// Advances one step forward. Returns `true` if the step changed.
    pub fn next_step(&mut self) -> bool {
        if let Some(next) = self.step.next() {
            self.step = next;
            true
        } else {
            false
        }
    }

    /// Moves one step backward. Returns `true` if the step changed.
    pub fn prev_step(&mut self) -> bool {
        if let Some(prev) = self.step.prev() {
            self.step = prev;
            true
        } else {
            false
        }
    }

    /// Jumps directly to `step`.
    pub fn go_to_step(&mut self, step: OobeStep) {
        self.step = step;
    }

    /// Resolves the active [`Locale`] (`locale` or OS detection when `None`).
    pub fn resolved_locale(&self) -> Locale {
        self.locale.unwrap_or_else(Locale::detect_system)
    }

    /// Updates locale selection and immediately applies it to [`pawsh_core::global_i18n`]
    /// so the entire OOBE window re-renders live in the newly selected language.
    pub fn set_locale(&mut self, locale: Option<Locale>) -> Locale {
        self.locale = locale;
        let resolved = self.resolved_locale();
        set_global_locale(resolved);
        resolved
    }

    /// Updates the observed OS appearance tone (e.g. when OS Light/Dark mode toggles live).
    pub fn set_system_tone(&mut self, tone: ThemeTone) {
        self.system_tone = tone;
        self.follow_preview_tone = None;
    }

    /// Updates the live detected OS system accent color.
    pub fn set_system_accent(&mut self, accent: Option<RgbColor>) {
        self.system_accent = accent;
    }

    /// Enables or disables following the live OS system accent color.
    /// Enabling clears any manual `accent_override`.
    pub fn set_use_system_accent(&mut self, enabled: bool) {
        self.use_system_accent = enabled;
        if enabled {
            self.accent_override = None;
        }
    }

    /// Selects `"Theme Default"` (`None`) or a manual accent swatch (`Some(color)`),
    /// cleanly disabling `use_system_accent`.
    pub fn set_accent_override(&mut self, color: Option<RgbColor>) {
        self.use_system_accent = false;
        self.accent_override = color;
    }

    /// Selects the appearance mode (`FollowSystem` / `Dark` / `Light`).
    pub fn set_appearance_mode(&mut self, mode: OobeAppearanceMode) {
        self.appearance_mode = mode;
        if mode != OobeAppearanceMode::FollowSystem {
            self.follow_preview_tone = None;
        }
    }

    /// In `FollowSystem` mode, previews either the selected Dark pair or Light pair live.
    pub fn set_follow_preview_tone(&mut self, tone: ThemeTone) {
        self.follow_preview_tone = Some(tone);
    }

    /// Returns the effective [`ThemeTone`] currently being live-previewed by the OOBE window.
    #[inline]
    pub const fn preview_tone(&self) -> ThemeTone {
        match self.appearance_mode {
            OobeAppearanceMode::FollowSystem => match self.follow_preview_tone {
                Some(override_tone) => override_tone,
                None => self.system_tone,
            },
            OobeAppearanceMode::Dark => ThemeTone::Dark,
            OobeAppearanceMode::Light => ThemeTone::Light,
        }
    }

    /// Selects a theme card by ID, updating the matching Dark or Light slot (and live preview).
    pub fn select_theme(&mut self, theme_id: &str) -> bool {
        let Some(opt) = self.themes.iter().find(|t| t.id == theme_id) else {
            return false;
        };
        let tone = opt.tone;
        let id = opt.id.clone();
        match tone {
            ThemeTone::Dark => self.dark_theme_id = id,
            ThemeTone::Light => self.light_theme_id = id,
        }
        if self.appearance_mode == OobeAppearanceMode::FollowSystem {
            self.follow_preview_tone = Some(tone);
        } else {
            self.appearance_mode = match tone {
                ThemeTone::Dark => OobeAppearanceMode::Dark,
                ThemeTone::Light => OobeAppearanceMode::Light,
            };
        }
        true
    }

    /// Returns the theme ID currently being previewed on the OOBE window.
    pub fn preview_theme_id(&self) -> &str {
        match self.preview_tone() {
            ThemeTone::Dark => &self.dark_theme_id,
            ThemeTone::Light => &self.light_theme_id,
        }
    }

    /// Looks up a theme option by ID.
    pub fn find_theme(&self, id: &str) -> Option<&OobeThemeOption> {
        self.themes.iter().find(|t| t.id == id)
    }

    /// Returns the base [`ThemePalette`] currently selected for live preview (before color overrides).
    pub fn active_base_palette(&self) -> ThemePalette {
        let target_id = self.preview_theme_id();
        if let Some(opt) = self.find_theme(target_id) {
            return opt.palette.clone();
        }
        match self.preview_tone() {
            ThemeTone::Dark => ThemePalette::core_default(),
            ThemeTone::Light => ThemePalette::core_light_default(),
        }
    }

    /// Builds the live preview [`ThemePalette`] combining the active theme, optional live OS
    /// system accent color, and any manual color overrides.
    pub fn preview_palette(&self) -> ThemePalette {
        let mut base = self.active_base_palette();
        if self.use_system_accent
            && let Some(sys_accent) = self.system_accent
        {
            base = base.with_accent(sys_accent);
        }
        let manual_accent = if self.use_system_accent {
            None
        } else {
            self.accent_override
        };
        apply_color_overrides(
            &base,
            manual_accent,
            self.bg_override,
            self.cursor_color_override,
        )
    }

    /// Resolves a fresh [`ResolvedTheme`] for live rendering of the OOBE window itself.
    pub fn resolve_preview_theme(&self) -> Arc<ResolvedTheme> {
        let palette = self.preview_palette();
        Arc::new(ResolvedTheme::resolve(
            &palette,
            &SurfaceStyle::core_opaque(),
        ))
    }

    /// Applies one of the 3 curated plugin presets (`Recommended`, `Minimal`, `FullSuite`).
    pub fn apply_preset(&mut self, preset: OobePresetBundle) {
        self.enabled_plugins.clear();
        for plugin in &self.plugins {
            self.enabled_plugins
                .insert(plugin.id.clone(), preset.enables_plugin(plugin));
        }
    }

    /// Enables every presented plugin (`All On`).
    pub fn enable_all_plugins(&mut self) {
        self.apply_preset(OobePresetBundle::FullSuite);
    }

    /// Toggles a single plugin by ID. Returns the new enabled state if the plugin exists.
    pub fn toggle_plugin(&mut self, plugin_id: &str) -> Option<bool> {
        if !self.plugins.iter().any(|p| p.id == plugin_id) {
            return None;
        }
        let next = !self.is_plugin_enabled(plugin_id);
        self.enabled_plugins.insert(plugin_id.to_string(), next);
        Some(next)
    }

    /// Sets an explicit enabled state for `plugin_id`.
    pub fn set_plugin_enabled(&mut self, plugin_id: &str, enabled: bool) -> bool {
        if !self.plugins.iter().any(|p| p.id == plugin_id) {
            return false;
        }
        self.enabled_plugins.insert(plugin_id.to_string(), enabled);
        true
    }

    /// Returns whether `plugin_id` is currently enabled in wizard state.
    pub fn is_plugin_enabled(&self, plugin_id: &str) -> bool {
        self.enabled_plugins
            .get(plugin_id)
            .copied()
            .unwrap_or(false)
    }

    /// Counts how many presented plugins are currently enabled.
    pub fn enabled_plugin_count(&self) -> usize {
        self.plugins
            .iter()
            .filter(|p| self.is_plugin_enabled(&p.id))
            .count()
    }

    /// Counts `(enabled, total)` plugins within `category`.
    pub fn category_counts(&self, category: OobePluginCategory) -> (usize, usize) {
        let mut enabled = 0usize;
        let mut total = 0usize;
        for plugin in &self.plugins {
            if plugin.category == category {
                total += 1;
                if self.is_plugin_enabled(&plugin.id) {
                    enabled += 1;
                }
            }
        }
        (enabled, total)
    }

    /// Detects whether the current plugin selections match one of the built-in presets exactly.
    pub fn active_preset(&self) -> Option<OobePresetBundle> {
        if self.plugins.is_empty() {
            return None;
        }
        for preset in [
            OobePresetBundle::Recommended,
            OobePresetBundle::FullSuite,
            OobePresetBundle::Minimal,
        ] {
            let matches_all = self
                .plugins
                .iter()
                .all(|p| self.is_plugin_enabled(&p.id) == preset.enables_plugin(p));
            if matches_all {
                return Some(preset);
            }
        }
        None
    }

    /// Builds the final [`OobeResult`] snapshot ready for persistence and workbench startup.
    pub fn build_result(&self, skipped: bool) -> OobeResult {
        let follow_system_theme = self.appearance_mode == OobeAppearanceMode::FollowSystem;
        let active_theme_id = match self.appearance_mode {
            OobeAppearanceMode::Dark => self.dark_theme_id.clone(),
            OobeAppearanceMode::Light => self.light_theme_id.clone(),
            OobeAppearanceMode::FollowSystem => match self.system_tone {
                ThemeTone::Dark => self.dark_theme_id.clone(),
                ThemeTone::Light => self.light_theme_id.clone(),
            },
        };

        OobeResult {
            locale: self.locale,
            appearance_mode: self.appearance_mode,
            follow_system_theme,
            active_theme_id,
            dark_theme_id: self.dark_theme_id.clone(),
            light_theme_id: self.light_theme_id.clone(),
            use_system_accent: self.use_system_accent,
            accent_override: if self.use_system_accent {
                None
            } else {
                self.accent_override
            },
            bg_override: self.bg_override,
            cursor_color_override: self.cursor_color_override,
            cursor_blink_style: self.cursor_blink_style,
            enabled_plugins: self.enabled_plugins.clone(),
            skipped,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::current_locale;

    fn sample_state() -> OobeState {
        OobeState::new(OobeLaunchConfig {
            initial_locale: None,
            system_tone: ThemeTone::Dark,
            system_accent: Some(RgbColor::from_u32(0x0078D4)),
            initial_use_system_accent: false,
            themes: default_theme_options(),
            plugins: Some(full_catalog_plugin_options()),
            initial_cursor_blink_style: CursorBlinkStyle::StepBlink,
        })
    }

    #[test]
    fn step_navigation_walks_all_four_steps_and_clamps() {
        let mut state = sample_state();
        assert_eq!(state.step, OobeStep::Language);
        assert!(state.step.is_first());
        assert!(!state.prev_step());

        assert!(state.next_step());
        assert_eq!(state.step, OobeStep::ThemeAndColors);
        assert!(state.next_step());
        assert_eq!(state.step, OobeStep::Plugins);
        assert!(state.next_step());
        assert_eq!(state.step, OobeStep::Ready);
        assert!(state.step.is_last());
        assert!(!state.next_step());

        assert!(state.prev_step());
        assert_eq!(state.step, OobeStep::Plugins);
        state.go_to_step(OobeStep::Language);
        assert_eq!(state.step, OobeStep::Language);
    }

    #[test]
    fn plugin_presets_recommended_minimal_and_full_suite_behave_accurately() {
        let mut state = sample_state();
        assert_eq!(state.plugins.len(), 16);

        // Initialized to Recommended (10 core-polish & productivity plugins, not cluttered)
        assert_eq!(state.active_preset(), Some(OobePresetBundle::Recommended));
        assert_eq!(state.enabled_plugin_count(), 10);
        assert!(state.is_plugin_enabled("pawsh.themes"));
        assert!(state.is_plugin_enabled("pawsh.command_palette"));
        assert!(state.is_plugin_enabled("pawsh.ssh"));
        assert!(!state.is_plugin_enabled("pawsh.broadcast"));
        assert!(!state.is_plugin_enabled("pawsh.telemetry"));

        // FullSuite enables all 16
        state.apply_preset(OobePresetBundle::FullSuite);
        assert_eq!(state.active_preset(), Some(OobePresetBundle::FullSuite));
        assert_eq!(state.enabled_plugin_count(), 16);

        // Minimal keeps terminal ultra-clean (only pawsh.themes so Step 2 palette applies)
        state.apply_preset(OobePresetBundle::Minimal);
        assert_eq!(state.active_preset(), Some(OobePresetBundle::Minimal));
        assert_eq!(state.enabled_plugin_count(), 1);
        assert!(state.is_plugin_enabled("pawsh.themes"));
        assert!(!state.is_plugin_enabled("pawsh.status_bar"));

        // Toggling a single plugin moves to Custom (`None`)
        assert_eq!(state.toggle_plugin("pawsh.split_panes"), Some(true));
        assert_eq!(state.enabled_plugin_count(), 2);
        assert_eq!(state.active_preset(), None);

        // enable_all_plugins restores FullSuite
        state.enable_all_plugins();
        assert_eq!(state.enabled_plugin_count(), 16);
        assert_eq!(state.active_preset(), Some(OobePresetBundle::FullSuite));
    }

    #[test]
    fn live_locale_switching_updates_global_i18n_immediately() {
        let mut state = sample_state();
        let prev = current_locale();

        let zh = state.set_locale(Some(Locale::ZhCn));
        assert_eq!(zh, Locale::ZhCn);
        assert_eq!(current_locale(), Locale::ZhCn);
        assert_eq!(pawsh_core::t("oobe.action.launch"), "启动 Pawsh");

        let en = state.set_locale(Some(Locale::En));
        assert_eq!(en, Locale::En);
        assert_eq!(current_locale(), Locale::En);
        assert_eq!(pawsh_core::t("oobe.action.launch"), "Launch Pawsh");

        // Follow System resolves cleanly without panic
        let auto = state.set_locale(None);
        assert_eq!(state.locale, None);
        assert_eq!(current_locale(), auto);

        // Restore previous process locale cleanly
        set_global_locale(prev);
    }

    #[test]
    fn follow_system_theme_pairs_and_color_overrides_build_consistent_result() {
        let mut state = sample_state();
        assert_eq!(state.appearance_mode, OobeAppearanceMode::FollowSystem);
        assert_eq!(state.preview_tone(), ThemeTone::Dark);

        // Switching preview tone to Light previews the selected light theme live
        state.set_follow_preview_tone(ThemeTone::Light);
        assert_eq!(state.preview_tone(), ThemeTone::Light);
        assert!(state.preview_palette().is_light);

        // Apply accent, bg, and cursor overrides
        let custom_accent = RgbColor::from_u32(0x10B981);
        let custom_bg = RgbColor::from_u32(0x090B10);
        let custom_cursor = RgbColor::from_u32(0x22D3EE);
        state.accent_override = Some(custom_accent);
        state.bg_override = Some(custom_bg);
        state.cursor_color_override = Some(custom_cursor);
        state.cursor_blink_style = CursorBlinkStyle::SmoothFade;

        let preview = state.preview_palette();
        assert_eq!(preview.colors.accent, custom_accent);
        assert_eq!(preview.colors.term_bg, custom_bg);
        assert_eq!(preview.colors.cursor, custom_cursor);

        let result = state.build_result(false);
        assert!(result.follow_system_theme);
        assert!(result.has_color_overrides());
        assert_eq!(result.accent_override, Some(custom_accent));
        assert_eq!(result.bg_override, Some(custom_bg));
        assert_eq!(result.cursor_color_override, Some(custom_cursor));
        assert_eq!(result.cursor_blink_style, CursorBlinkStyle::SmoothFade);
        assert!(!result.skipped);

        // Apply onto AppConfig cleanly
        let mut app_cfg = AppConfig::default();
        assert!(app_cfg.is_first_run());
        result.apply_to_app_config(&mut app_cfg);
        assert!(!app_cfg.is_first_run());
        assert!(app_cfg.ui.oobe_completed);
        assert_eq!(
            app_cfg.terminal.cursor_blink_style,
            CursorBlinkStyle::SmoothFade
        );
        assert_eq!(
            app_cfg
                .plugins
                .raw_settings("pawsh.themes")
                .and_then(|v| v.get("follow_system"))
                .and_then(toml::Value::as_bool),
            Some(true)
        );
        assert!(app_cfg.plugins.is_enabled("pawsh.themes", false));
        assert!(!app_cfg.plugins.is_enabled("pawsh.broadcast", true));

        // Explicit Light mode sets follow_system_theme = false and active_theme_id = light_theme_id
        state.set_appearance_mode(OobeAppearanceMode::Light);
        let light_result = state.build_result(false);
        assert!(!light_result.follow_system_theme);
        assert_eq!(light_result.active_theme_id, light_result.light_theme_id);
    }

    #[test]
    fn skipped_result_only_marks_oobe_completed() {
        let state = sample_state();
        let skipped = state.build_result(true);
        assert!(skipped.skipped);

        let mut cfg = AppConfig {
            ui: pawsh_config::UiSettings {
                locale: Some(Locale::En),
                oobe_completed: false,
            },
            ..AppConfig::default()
        };
        skipped.apply_to_app_config(&mut cfg);
        assert!(cfg.ui.oobe_completed);
        assert_eq!(cfg.ui.locale, Some(Locale::En));
        assert!(cfg.plugins.raw_settings("pawsh.themes").is_none());
    }

    #[test]
    fn persist_color_overrides_writes_valid_theme_toml_files() {
        let mut state = sample_state();
        let accent = RgbColor::from_u32(0xA855F7);
        state.accent_override = Some(accent);
        state.set_appearance_mode(OobeAppearanceMode::Dark);
        let result = state.build_result(false);

        let unique = format!(
            "pawsh-oobe-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let root = std::env::temp_dir().join(unique);
        result.persist_color_overrides(&root, &state.themes);

        let written_path = root
            .join("themes")
            .join(format!("{}.toml", result.active_theme_id));
        let raw = std::fs::read_to_string(&written_path).expect("customized theme file written");
        let parsed: ThemePalette = toml::from_str(&raw).expect("valid ThemePalette TOML");
        assert_eq!(parsed.id, result.active_theme_id);
        assert_eq!(parsed.colors.accent, accent);
        assert!(!parsed.builtin);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn system_accent_toggle_previews_live_persists_setting_and_avoids_stale_override_file() {
        let mut cfg = AppConfig::default();
        cfg.plugins.set_raw(
            "pawsh.themes",
            toml::toml! {
                use_system_accent = true
            }
            .into(),
        );
        let mut launch = OobeLaunchConfig::from_app_config(&cfg, ThemeTone::Dark);
        assert!(launch.initial_use_system_accent);
        launch.system_accent = Some(RgbColor::from_u32(0xFFCC00));

        let mut state = OobeState::new(launch);
        assert!(state.use_system_accent);

        // Dark preview keeps bright yellow vibrant; Light preview clamps luminance <= 0.42
        let dark_preview = state.preview_palette();
        assert_eq!(dark_preview.colors.accent, RgbColor::from_u32(0xFFCC00));
        state.set_follow_preview_tone(ThemeTone::Light);
        let light_preview = state.preview_palette();
        assert!(light_preview.is_light);
        assert!(
            light_preview.colors.accent.relative_luminance()
                <= pawsh_core::LIGHT_ACCENT_LUMINANCE_CEILING
        );

        // Selecting a manual swatch turns off use_system_accent; re-enabling clears accent_override
        let manual = RgbColor::from_u32(0x10B981);
        state.set_accent_override(Some(manual));
        assert!(!state.use_system_accent);
        assert_eq!(state.accent_override, Some(manual));
        assert_eq!(state.preview_palette().colors.accent, manual);

        state.set_use_system_accent(true);
        assert!(state.use_system_accent);
        assert_eq!(state.accent_override, None);

        let result = state.build_result(false);
        assert!(result.use_system_accent);
        assert_eq!(result.accent_override, None);
        assert!(!result.has_color_overrides());

        // apply_to_app_config writes use_system_accent = true and persist_color_overrides skips stale file
        let mut out_cfg = AppConfig::default();
        result.apply_to_app_config(&mut out_cfg);
        assert_eq!(
            out_cfg
                .plugins
                .raw_settings("pawsh.themes")
                .and_then(|v| v.get("use_system_accent"))
                .and_then(toml::Value::as_bool),
            Some(true)
        );

        let unique = format!(
            "pawsh-oobe-sys-accent-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        );
        let root = std::env::temp_dir().join(unique);
        result.persist_color_overrides(&root, &state.themes);
        assert!(
            !root.join("themes").exists(),
            "use_system_accent without bg/cursor overrides must not write stale theme override files"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
