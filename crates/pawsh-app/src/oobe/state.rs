//! Zero-plugin-coupled state machine, data bridge, preset bundles, and live theme/locale
//! resolution for the Pawsh Out-of-Box Experience (OOBE) first-run setup wizard.
//!
//! Compiles cleanly under `--no-default-features` with zero mandatory dependencies on any
//! `pawsh-plugin-*` crate, while seamlessly populating built-in themes and compiled plugins
//! when optional Cargo feature flags are enabled.

use crate::oobe::i18n::{OobeKey, ensure_oobe_i18n_registered};
use pawsh_config::{AppConfig, ConfigStore};
use pawsh_core::{
    CursorBlinkStyle, Locale, RgbColor, SurfaceStyle, SystemHighContrast, ThemePalette, ThemeTone,
    set_global_locale,
};
use pawsh_ui::motion::{
    MotionPolicy, MotionPreset, MotionSettings, ReducedMotionMode, detect_os_reduce_motion,
};
use pawsh_ui::{IconName, ResolvedTheme};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Base duration (ms) for the OOBE completion/skip exit lift-and-fade handoff.
pub const OOBE_EXIT_BASE_MS: u64 = 180;

/// Stable plugin identifier for the optional encrypted Cloud Sync plugin (zero crate coupling!).
pub const OOBE_CLOUD_SYNC_PLUGIN_ID: &str = "pawsh.cloud_sync";
/// Minimum debounced auto-sync interval configurable during OOBE onboarding (15 seconds).
pub const OOBE_AUTO_SYNC_MIN_SECS: u64 = 15;
/// Maximum debounced auto-sync interval configurable during OOBE onboarding (1 hour).
pub const OOBE_AUTO_SYNC_MAX_SECS: u64 = 3_600;
/// Default debounced auto-sync interval when the user opts in during onboarding (60 seconds).
pub const OOBE_AUTO_SYNC_DEFAULT_SECS: u64 = 60;
/// Curated debounced auto-sync interval presets offered in OOBE Step 3.
pub const OOBE_AUTO_SYNC_INTERVAL_PRESETS: [u64; 5] = [15, 30, 60, 300, 900];

/// Ordered motion performance presets exposed in the OOBE Step 2 segmented control.
pub const OOBE_MOTION_PRESETS: [MotionPreset; 4] = [
    MotionPreset::Ultra,
    MotionPreset::Balanced,
    MotionPreset::LowEnd,
    MotionPreset::Off,
];

/// Returns the typed localized short label [`OobeKey`] for `preset` inside OOBE.
#[inline]
#[must_use]
pub const fn oobe_motion_preset_label_msg(preset: MotionPreset) -> OobeKey {
    match preset {
        MotionPreset::Ultra => OobeKey::MotionPresetUltra,
        MotionPreset::Balanced => OobeKey::MotionPresetBalanced,
        MotionPreset::LowEnd => OobeKey::MotionPresetLowEnd,
        MotionPreset::Minimal => OobeKey::MotionPresetMinimal,
        MotionPreset::Off => OobeKey::MotionPresetOff,
    }
}

/// Returns the localized short label i18n key for `preset` inside OOBE.
#[inline]
#[must_use]
pub const fn oobe_motion_preset_label_key(preset: MotionPreset) -> &'static str {
    oobe_motion_preset_label_msg(preset).key()
}

/// Returns the typed localized descriptive hint [`OobeKey`] for `preset` inside OOBE.
#[inline]
#[must_use]
pub const fn oobe_motion_preset_hint_msg(preset: MotionPreset) -> OobeKey {
    match preset {
        MotionPreset::Ultra => OobeKey::MotionHintUltra,
        MotionPreset::Balanced => OobeKey::MotionHintBalanced,
        MotionPreset::LowEnd => OobeKey::MotionHintLowEnd,
        MotionPreset::Minimal => OobeKey::MotionHintMinimal,
        MotionPreset::Off => OobeKey::MotionHintOff,
    }
}

/// Returns the localized descriptive hint i18n key for `preset` inside OOBE.
#[inline]
#[must_use]
pub const fn oobe_motion_preset_hint_key(preset: MotionPreset) -> &'static str {
    oobe_motion_preset_hint_msg(preset).key()
}

/// Advances the quick OOBE header motion pill across `Balanced -> LowEnd -> Off -> Ultra -> Balanced`.
#[inline]
#[must_use]
pub const fn next_oobe_quick_motion_preset(current: MotionPreset) -> MotionPreset {
    match current {
        MotionPreset::Ultra => MotionPreset::Balanced,
        MotionPreset::Balanced => MotionPreset::LowEnd,
        MotionPreset::LowEnd | MotionPreset::Minimal => MotionPreset::Off,
        MotionPreset::Off => MotionPreset::Ultra,
    }
}

/// Resolves the active [`MotionPolicy`] for the OOBE window from persisted [`MotionSettings`],
/// whether `pawsh.motion` is enabled, Core's `ui.reduce_motion` fallback, and OS reduced motion.
///
/// Preserves Pawsh's microkernel invariant: when `motion_plugin_enabled` is `false`
/// (e.g. `--no-plugins`, `--no-default-features`, or disabled in config/Step 3), falls back
/// cleanly to [`MotionPolicy::instant`] with zero animation frames.
#[must_use]
pub fn resolve_oobe_motion_policy(
    settings: &MotionSettings,
    motion_plugin_enabled: bool,
    core_reduce_motion: Option<bool>,
    os_reduce_motion: bool,
) -> MotionPolicy {
    if !motion_plugin_enabled {
        return MotionPolicy::instant();
    }
    let effective_os_reduce = core_reduce_motion.unwrap_or(os_reduce_motion);
    MotionPolicy::from_settings(settings, effective_os_reduce)
}

/// Computes the OOBE completion/skip exit lift-and-fade handoff duration under `policy`.
///
/// Returns [`Duration::ZERO`] on `LowEnd`, `Minimal`, `Off`, or reduced motion so low-end
/// hardware hands off instantaneously to the main workbench.
#[inline]
#[must_use]
pub fn oobe_exit_duration(policy: &MotionPolicy) -> Duration {
    if !policy.should_animate_oobe_slide() || policy.effective_reduced_motion() {
        return Duration::ZERO;
    }
    policy.scale_duration(Duration::from_millis(OOBE_EXIT_BASE_MS))
}

/// Re-entrancy guard preventing double-launch or conflicting Finish/Skip triggers while
/// the OOBE exit handoff animation is in flight.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OobeExitGuard {
    in_flight: Option<bool>,
    completed: bool,
}

impl OobeExitGuard {
    /// Creates an idle exit guard.
    #[inline]
    #[must_use]
    pub const fn new() -> Self {
        Self {
            in_flight: None,
            completed: false,
        }
    }

    /// Attempts to begin the completion (`skipped = false`) or skip (`skipped = true`) exit flow.
    ///
    /// Returns `true` only on the first trigger; subsequent clicks or keypresses while exiting
    /// or after completion return `false`.
    #[inline]
    pub fn try_begin(&mut self, skipped: bool) -> bool {
        if self.in_flight.is_some() || self.completed {
            return false;
        }
        self.in_flight = Some(skipped);
        true
    }

    /// Marks the exit handoff as finalized and returns the original `skipped` flag once.
    #[inline]
    pub fn try_complete(&mut self) -> Option<bool> {
        if self.completed {
            return None;
        }
        let skipped = self.in_flight.take()?;
        self.completed = true;
        Some(skipped)
    }

    /// Returns `true` once an exit/skip flow has started (in flight or finished).
    #[inline]
    #[must_use]
    pub const fn is_exiting_or_done(self) -> bool {
        self.in_flight.is_some() || self.completed
    }

    /// Returns `Some(skipped)` while an exit animation is actively in flight.
    #[inline]
    #[must_use]
    pub const fn pending_skipped(self) -> Option<bool> {
        self.in_flight
    }
}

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

    #[inline]
    #[must_use]
    pub const fn short_label_msg(self) -> OobeKey {
        match self {
            Self::Language => OobeKey::Step1Short,
            Self::ThemeAndColors => OobeKey::Step2Short,
            Self::Plugins => OobeKey::Step3Short,
            Self::Ready => OobeKey::Step4Short,
        }
    }

    pub const fn short_label_key(self) -> &'static str {
        self.short_label_msg().key()
    }

    #[inline]
    #[must_use]
    pub const fn title_msg(self) -> OobeKey {
        match self {
            Self::Language => OobeKey::Step1Title,
            Self::ThemeAndColors => OobeKey::Step2Title,
            Self::Plugins => OobeKey::Step3Title,
            Self::Ready => OobeKey::Step4Title,
        }
    }

    pub const fn title_key(self) -> &'static str {
        self.title_msg().key()
    }

    /// Returns the optional subtitle [`OobeKey`] for this step (`Some` only for Step 1).
    #[inline]
    #[must_use]
    pub const fn subtitle_key(self) -> Option<OobeKey> {
        match self {
            Self::Language | Self::ThemeAndColors | Self::Plugins | Self::Ready => None,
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

    #[inline]
    #[must_use]
    pub const fn label_msg(self) -> OobeKey {
        match self {
            Self::FollowSystem => OobeKey::ThemeModeFollowSystem,
            Self::Dark => OobeKey::ThemeModeDark,
            Self::Light => OobeKey::ThemeModeLight,
        }
    }

    pub const fn label_key(self) -> &'static str {
        self.label_msg().key()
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

    #[inline]
    #[must_use]
    pub const fn label_msg(self) -> OobeKey {
        match self {
            Self::Appearance => OobeKey::PluginsCatAppearance,
            Self::Productivity => OobeKey::PluginsCatProductivity,
            Self::RemoteSsh => OobeKey::PluginsCatRemoteSsh,
            Self::Workspace => OobeKey::PluginsCatWorkspace,
        }
    }

    pub const fn label_key(self) -> &'static str {
        self.label_msg().key()
    }

    pub const fn icon(self) -> IconName {
        match self {
            Self::Appearance => IconName::Palette,
            Self::Productivity => IconName::Zap,
            Self::RemoteSsh => IconName::Server,
            Self::Workspace => IconName::LayoutGrid,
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
        IconName::for_plugin(self.id.as_str()).unwrap_or_else(|| self.category.icon())
    }
}

/// One-click plugin preset bundles offered in Step 3.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OobePresetBundle {
    /// Core visual polish + key productivity plugins without crowding every bar.
    Recommended,
    /// Ultra-clean minimal setup (retains only `pawsh.themes` if available so Step 2's palette applies).
    Minimal,
    /// Enables every compiled plugin (all 33 in default builds: 32 built-in + `pawsh.external_runtime`).
    FullSuite,
}

impl OobePresetBundle {
    pub const ALL: [Self; 3] = [Self::Recommended, Self::FullSuite, Self::Minimal];

    #[inline]
    #[must_use]
    pub const fn label_msg(self) -> OobeKey {
        match self {
            Self::Recommended => OobeKey::PluginsPresetRecommended,
            Self::Minimal => OobeKey::PluginsPresetMinimal,
            Self::FullSuite => OobeKey::PluginsPresetFullSuite,
        }
    }

    pub const fn label_key(self) -> &'static str {
        self.label_msg().key()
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
#[derive(Clone, Debug, PartialEq)]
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
    /// Updated `pawsh.motion` settings when the user changed the animation preset in OOBE.
    pub motion_settings: Option<MotionSettings>,
    /// Whether `pawsh.cloud_sync` was compiled AND enabled when finishing OOBE.
    pub cloud_sync_available: bool,
    /// Opt-in Cloud Sync debounced auto-sync preference chosen during OOBE (default `false`!).
    pub cloud_sync_auto_sync: bool,
    /// Configured Cloud Sync debounce interval in seconds (`15..=3600`, default `60`).
    pub cloud_sync_debounce_secs: u64,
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

        if let Some(ref motion_settings) = self.motion_settings
            && let Err(err) = config
                .plugins
                .set_typed("pawsh.motion", &motion_settings.clamped())
        {
            tracing::warn!(?err, "failed to serialize OOBE motion settings");
        }

        // Persist decoupled opt-in Cloud Sync auto-sync preference ONLY when `pawsh.cloud_sync`
        // is present & enabled (keeps `--no-default-features` and disabled configs 100% clean!).
        if self.cloud_sync_available {
            let mut cs_table = config
                .plugins
                .raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID)
                .and_then(toml::Value::as_table)
                .cloned()
                .unwrap_or_default();
            cs_table.insert(
                "auto_sync".to_string(),
                toml::Value::Boolean(self.cloud_sync_auto_sync),
            );
            let clamped_secs = self
                .cloud_sync_debounce_secs
                .clamp(OOBE_AUTO_SYNC_MIN_SECS, OOBE_AUTO_SYNC_MAX_SECS);
            if let Ok(secs_i64) = i64::try_from(clamped_secs) {
                cs_table.insert(
                    "auto_sync_debounce_secs".to_string(),
                    toml::Value::Integer(secs_i64),
                );
            }
            config
                .plugins
                .set_raw(OOBE_CLOUD_SYNC_PLUGIN_ID, toml::Value::Table(cs_table));
        }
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
            OobeThemeOption::from_palette(ThemePalette::core_high_contrast_dark()),
            OobeThemeOption::from_palette(ThemePalette::core_high_contrast_light()),
        ]
    }
}

/// Returns the complete 33-plugin catalog metadata (32 built-in plugins + `pawsh.external_runtime`,
/// with zero compile-time coupling to plugin crates).
pub fn full_catalog_plugin_options() -> Vec<OobePluginOption> {
    vec![
        // Appearance (5)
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
        OobePluginOption::new(
            "pawsh.minimap",
            "oobe.plugin.minimap.name",
            "oobe.plugin.minimap.desc",
            OobePluginCategory::Appearance,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.minimap"]),
        // Productivity (13)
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
        OobePluginOption::new(
            "pawsh.search",
            "oobe.plugin.search.name",
            "oobe.plugin.search.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.console_search"]),
        OobePluginOption::new(
            "pawsh.notifications",
            "oobe.plugin.notifications.name",
            "oobe.plugin.notifications.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_dependencies(["pawsh.command_blocks"])
        .with_feature_tags(["oobe.tag.notifications"]),
        OobePluginOption::new(
            "pawsh.quick_launch",
            "oobe.plugin.quick_launch.name",
            "oobe.plugin.quick_launch.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.quick_launch"]),
        OobePluginOption::new(
            "pawsh.history",
            "oobe.plugin.history.name",
            "oobe.plugin.history.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.history_panel"]),
        OobePluginOption::new(
            "pawsh.shortcuts_hud",
            "oobe.plugin.shortcuts_hud.name",
            "oobe.plugin.shortcuts_hud.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.shortcuts_hud"]),
        OobePluginOption::new(
            "pawsh.cloud_sync",
            "oobe.plugin.cloud_sync.name",
            "oobe.plugin.cloud_sync.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.cloud_sync"]),
        OobePluginOption::new(
            "pawsh.snippets",
            "oobe.plugin.snippets.name",
            "oobe.plugin.snippets.desc",
            OobePluginCategory::Productivity,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.snippets"]),
        OobePluginOption::new(
            "pawsh.runbooks",
            "oobe.plugin.runbooks.name",
            "oobe.plugin.runbooks.desc",
            OobePluginCategory::Productivity,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.runbooks"]),
        OobePluginOption::new(
            "pawsh.triggers",
            "oobe.plugin.triggers.name",
            "oobe.plugin.triggers.desc",
            OobePluginCategory::Productivity,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.triggers"]),
        OobePluginOption::new(
            "pawsh.recorder",
            "oobe.plugin.recorder.name",
            "oobe.plugin.recorder.desc",
            OobePluginCategory::Productivity,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.recorder"]),
        OobePluginOption::new(
            "pawsh.ai",
            "oobe.plugin.ai.name",
            "oobe.plugin.ai.desc",
            OobePluginCategory::Productivity,
            false,
            false,
        )
        .with_feature_tags(["oobe.tag.ai"]),
        // Remote & Transports (8)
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
        OobePluginOption::new(
            "pawsh.containers",
            "oobe.plugin.containers.name",
            "oobe.plugin.containers.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.containers"]),
        OobePluginOption::new(
            "pawsh.mosh",
            "oobe.plugin.mosh.name",
            "oobe.plugin.mosh.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.mosh"]),
        OobePluginOption::new(
            "pawsh.serial",
            "oobe.plugin.serial.name",
            "oobe.plugin.serial.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.serial"]),
        OobePluginOption::new(
            "pawsh.telnet",
            "oobe.plugin.telnet.name",
            "oobe.plugin.telnet.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.telnet"]),
        OobePluginOption::new(
            "pawsh.vnc",
            "oobe.plugin.vnc.name",
            "oobe.plugin.vnc.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.vnc"]),
        OobePluginOption::new(
            "pawsh.rdp",
            "oobe.plugin.rdp.name",
            "oobe.plugin.rdp.desc",
            OobePluginCategory::RemoteSsh,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.rdp"]),
        // Workspace (7)
        OobePluginOption::new(
            "pawsh.tabs",
            "oobe.plugin.tabs.name",
            "oobe.plugin.tabs.desc",
            OobePluginCategory::Workspace,
            true,
            true,
        )
        .with_feature_tags(["oobe.tag.tab_groups"]),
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
        OobePluginOption::new(
            "pawsh.mux",
            "oobe.plugin.mux.name",
            "oobe.plugin.mux.desc",
            OobePluginCategory::Workspace,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.mux"]),
        OobePluginOption::new(
            "pawsh.external_runtime",
            "oobe.plugin.external_runtime.name",
            "oobe.plugin.external_runtime.desc",
            OobePluginCategory::Workspace,
            true,
            false,
        )
        .with_feature_tags(["oobe.tag.external_runtime"]),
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

#[allow(
    clippy::match_like_matches_macro,
    reason = "one arm per plugin feature flag keeps compile-time feature mapping readable"
)]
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
        "pawsh.tabs" => cfg!(feature = "plugin-tabs"),
        "pawsh.search" => cfg!(feature = "plugin-search"),
        "pawsh.minimap" => cfg!(feature = "plugin-minimap"),
        "pawsh.notifications" => cfg!(feature = "plugin-notifications"),
        "pawsh.quick_launch" => cfg!(feature = "plugin-quick-launch"),
        "pawsh.history" => cfg!(feature = "plugin-history"),
        "pawsh.cloud_sync" => cfg!(feature = "plugin-cloud-sync"),
        "pawsh.shortcuts_hud" => cfg!(feature = "plugin-shortcuts-hud"),
        "pawsh.snippets" => cfg!(feature = "plugin-snippets"),
        "pawsh.runbooks" => cfg!(feature = "plugin-runbooks"),
        "pawsh.triggers" => cfg!(feature = "plugin-triggers"),
        "pawsh.recorder" => cfg!(feature = "plugin-recorder"),
        "pawsh.ai" => cfg!(feature = "plugin-ai"),
        "pawsh.containers" => cfg!(feature = "plugin-containers"),
        "pawsh.mosh" => cfg!(feature = "plugin-mosh"),
        "pawsh.serial" => cfg!(feature = "plugin-serial"),
        "pawsh.telnet" => cfg!(feature = "plugin-telnet"),
        "pawsh.vnc" => cfg!(feature = "plugin-vnc"),
        "pawsh.rdp" => cfg!(feature = "plugin-rdp"),
        "pawsh.mux" => cfg!(feature = "plugin-mux"),
        "pawsh.external_runtime" => cfg!(feature = "external-plugins"),
        _ => false,
    }
}

/// Maps a known plugin dependency ID to its typed short localized [`OobeKey`].
#[inline]
#[must_use]
pub fn dependency_label_msg(plugin_id: &str) -> OobeKey {
    if plugin_id == "pawsh.status_bar" {
        OobeKey::DepStatusBar
    } else if plugin_id == "pawsh.command_blocks" {
        OobeKey::DepCommandBlocks
    } else {
        OobeKey::DepSsh
    }
}

/// Maps a known plugin dependency ID to its short localized i18n key.
pub fn dependency_label_key(plugin_id: &str) -> &'static str {
    dependency_label_msg(plugin_id).key()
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
    /// Detected OS High Contrast accessibility state (when active on the host OS).
    pub system_high_contrast: SystemHighContrast,
    /// Pre-loaded `[plugins.settings."pawsh.themes"].use_system_accent` flag.
    pub initial_use_system_accent: bool,
    /// Optional explicit theme catalog; defaults to [`default_theme_options`] when empty.
    pub themes: Vec<OobeThemeOption>,
    /// Optional explicit plugin catalog; defaults to [`compiled_plugin_options`] when `None`.
    pub plugins: Option<Vec<OobePluginOption>>,
    /// Initial cursor blink style (pre-populated from existing `AppConfig` if re-running OOBE).
    pub initial_cursor_blink_style: CursorBlinkStyle,
    /// Pre-loaded `[plugins.settings."pawsh.motion"]` settings (defaults to `Balanced`).
    pub initial_motion_settings: MotionSettings,
    /// Whether `pawsh.motion` is compiled and allowed to animate (false under `--no-plugins` /
    /// `--no-default-features` / disabled in config -> instant fallback).
    pub motion_plugin_enabled: bool,
    /// Optional Core `ui.reduce_motion` accessibility fallback override.
    pub core_reduce_motion: Option<bool>,
    /// Detected operating system reduced-motion accessibility preference.
    pub os_reduce_motion: bool,
    /// Pre-loaded opt-in Cloud Sync auto-sync toggle (strictly `false` by default).
    pub initial_cloud_sync_auto_sync: bool,
    /// Pre-loaded Cloud Sync debounce interval in seconds (`15..=3600`, default `60`).
    pub initial_cloud_sync_debounce_secs: u64,
}

impl Default for OobeLaunchConfig {
    fn default() -> Self {
        Self {
            initial_locale: None,
            system_tone: ThemeTone::Dark,
            system_accent: None,
            system_high_contrast: SystemHighContrast::inactive(),
            initial_use_system_accent: false,
            themes: default_theme_options(),
            plugins: None,
            initial_cursor_blink_style: CursorBlinkStyle::StepBlink,
            initial_motion_settings: MotionSettings::default(),
            motion_plugin_enabled: cfg!(feature = "plugin-motion"),
            core_reduce_motion: None,
            os_reduce_motion: false,
            initial_cloud_sync_auto_sync: false,
            initial_cloud_sync_debounce_secs: OOBE_AUTO_SYNC_DEFAULT_SECS,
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
        let initial_motion_settings = config
            .plugins
            .get_typed::<MotionSettings>("pawsh.motion")
            .clamped();
        let motion_plugin_enabled =
            cfg!(feature = "plugin-motion") && config.plugins.is_enabled("pawsh.motion", true);
        let cs_raw = config.plugins.raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID);
        let initial_cloud_sync_auto_sync = cs_raw
            .and_then(|v| v.get("auto_sync"))
            .and_then(toml::Value::as_bool)
            .unwrap_or(false);
        let initial_cloud_sync_debounce_secs = cs_raw
            .and_then(|v| v.get("auto_sync_debounce_secs"))
            .and_then(toml::Value::as_integer)
            .and_then(|n| u64::try_from(n).ok())
            .map_or(OOBE_AUTO_SYNC_DEFAULT_SECS, |s| {
                s.clamp(OOBE_AUTO_SYNC_MIN_SECS, OOBE_AUTO_SYNC_MAX_SECS)
            });
        Self {
            initial_locale: config.ui.locale,
            system_tone,
            system_accent: pawsh_ui::detect_system_accent(),
            system_high_contrast: pawsh_ui::detect_system_high_contrast_cached(),
            initial_use_system_accent,
            themes: default_theme_options(),
            plugins: None,
            initial_cursor_blink_style: config.terminal.cursor_blink_style,
            initial_motion_settings,
            motion_plugin_enabled,
            core_reduce_motion: config.ui.reduce_motion,
            os_reduce_motion: detect_os_reduce_motion(),
            initial_cloud_sync_auto_sync,
            initial_cloud_sync_debounce_secs,
        }
    }

    /// Applies CLI launch overrides (`--no-plugins`, `--disable-plugin`, `--enable-plugin`,
    /// `--reduce-motion`, `--motion-preset <slug>`) cleanly onto this launch config.
    pub fn apply_cli_motion_overrides(
        &mut self,
        no_plugins: bool,
        enable_plugins: &[String],
        disable_plugins: &[String],
        plugin_flags: &[(String, Option<String>)],
    ) {
        if no_plugins || disable_plugins.iter().any(|id| id == "pawsh.motion") {
            self.motion_plugin_enabled = false;
        } else if cfg!(feature = "plugin-motion")
            && enable_plugins.iter().any(|id| id == "pawsh.motion")
        {
            self.motion_plugin_enabled = true;
        }

        for (flag, value) in plugin_flags {
            match flag.as_str() {
                "--reduce-motion" => {
                    self.initial_motion_settings.reduced_motion_mode =
                        ReducedMotionMode::AlwaysReduce;
                }
                "--motion-preset" => {
                    if let Some(slug) = value.as_deref()
                        && let Some(preset) = MotionPreset::from_slug(slug)
                    {
                        self.initial_motion_settings.apply_preset(preset);
                    }
                }
                _ => {}
            }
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
    /// Active motion settings live-previewed inside OOBE (persisted when `motion_modified`).
    pub motion_settings: MotionSettings,
    /// `true` once the user explicitly chooses a motion preset inside OOBE.
    pub motion_modified: bool,
    /// Whether `pawsh.motion` was compiled and allowed at launch.
    pub motion_plugin_enabled: bool,
    /// Optional Core `ui.reduce_motion` override from `AppConfig`.
    pub core_reduce_motion: Option<bool>,
    /// Latest detected OS reduced-motion preference.
    pub os_reduce_motion: bool,
    /// Opt-in Cloud Sync debounced auto-sync preference (default `false`!).
    pub cloud_sync_auto_sync: bool,
    /// Debounced auto-sync interval in seconds (`15..=3600`, default `60`).
    pub cloud_sync_debounce_secs: u64,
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
        let prefer_hc = config.system_high_contrast.active;
        let effective_tone = config
            .system_high_contrast
            .effective_tone(config.system_tone);
        let dark_theme_id = if prefer_hc {
            themes
                .iter()
                .find(|t| t.tone == ThemeTone::Dark && t.palette.high_contrast)
                .or_else(|| themes.iter().find(|t| t.tone == ThemeTone::Dark))
                .or_else(|| themes.first())
                .map_or_else(
                    || ThemePalette::core_high_contrast_dark().id,
                    |t| t.id.clone(),
                )
        } else {
            themes
                .iter()
                .find(|t| t.tone == ThemeTone::Dark && !t.palette.high_contrast)
                .or_else(|| themes.iter().find(|t| t.tone == ThemeTone::Dark))
                .or_else(|| themes.first())
                .map_or_else(|| ThemePalette::core_default().id, |t| t.id.clone())
        };
        let light_theme_id = if prefer_hc {
            themes
                .iter()
                .find(|t| t.tone == ThemeTone::Light && t.palette.high_contrast)
                .or_else(|| themes.iter().find(|t| t.tone == ThemeTone::Light))
                .or_else(|| themes.first())
                .map_or_else(
                    || ThemePalette::core_high_contrast_light().id,
                    |t| t.id.clone(),
                )
        } else {
            themes
                .iter()
                .find(|t| t.tone == ThemeTone::Light && !t.palette.high_contrast)
                .or_else(|| themes.iter().find(|t| t.tone == ThemeTone::Light))
                .or_else(|| themes.first())
                .map_or_else(|| ThemePalette::core_light_default().id, |t| t.id.clone())
        };

        let plugins = config.plugins.unwrap_or_else(compiled_plugin_options);

        let mut state = Self {
            step: OobeStep::Language,
            locale: config.initial_locale,
            appearance_mode: OobeAppearanceMode::FollowSystem,
            system_tone: effective_tone,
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
            motion_settings: config.initial_motion_settings.clamped(),
            motion_modified: false,
            motion_plugin_enabled: config.motion_plugin_enabled,
            core_reduce_motion: config.core_reduce_motion,
            os_reduce_motion: config.os_reduce_motion,
            cloud_sync_auto_sync: config.initial_cloud_sync_auto_sync,
            cloud_sync_debounce_secs: config
                .initial_cloud_sync_debounce_secs
                .clamp(OOBE_AUTO_SYNC_MIN_SECS, OOBE_AUTO_SYNC_MAX_SECS),
        };
        state.apply_preset(OobePresetBundle::Recommended);
        state
    }

    /// Returns `true` ONLY when `pawsh.cloud_sync` is compiled into this build AND currently
    /// enabled in Step 3's plugin selection (cleanly hidden under `--no-default-features` or
    /// when disabled!).
    #[must_use]
    pub fn show_cloud_sync_onboarding(&self) -> bool {
        self.plugins
            .iter()
            .any(|p| p.id == OOBE_CLOUD_SYNC_PLUGIN_ID)
            && self.is_plugin_enabled(OOBE_CLOUD_SYNC_PLUGIN_ID)
    }

    /// Toggles the opt-in Cloud Sync debounced auto-sync onboarding preference.
    pub fn toggle_cloud_sync_auto_sync(&mut self) -> bool {
        self.cloud_sync_auto_sync = !self.cloud_sync_auto_sync;
        self.cloud_sync_auto_sync
    }

    /// Sets the clamped Cloud Sync debounce interval (`15..=3600` seconds).
    pub fn set_cloud_sync_debounce_secs(&mut self, secs: u64) -> u64 {
        self.cloud_sync_debounce_secs =
            secs.clamp(OOBE_AUTO_SYNC_MIN_SECS, OOBE_AUTO_SYNC_MAX_SECS);
        self.cloud_sync_debounce_secs
    }

    /// Returns whether `pawsh.motion` is effectively active inside the OOBE wizard.
    #[must_use]
    pub fn effective_motion_plugin_enabled(&self) -> bool {
        if !self.motion_plugin_enabled {
            return false;
        }
        if self.plugins.iter().any(|p| p.id == "pawsh.motion") {
            self.is_plugin_enabled("pawsh.motion")
        } else {
            true
        }
    }

    /// Resolves the live [`MotionPolicy`] currently governing OOBE transitions and controls.
    #[must_use]
    pub fn effective_motion_policy(&self) -> MotionPolicy {
        resolve_oobe_motion_policy(
            &self.motion_settings,
            self.effective_motion_plugin_enabled(),
            self.core_reduce_motion,
            self.os_reduce_motion,
        )
    }

    /// Returns the effective high-level [`MotionPreset`] displayed in OOBE controls.
    #[must_use]
    pub fn effective_motion_preset(&self) -> MotionPreset {
        let policy = self.effective_motion_policy();
        if !policy.enabled || policy.effective_reduced_motion() {
            MotionPreset::Off
        } else {
            self.motion_settings
                .matched_preset()
                .unwrap_or(self.motion_settings.preset)
        }
    }

    /// Returns `true` when OS/Core reduced motion is currently suppressing a non-Off preset.
    #[must_use]
    pub fn is_os_reduced_motion_active(&self) -> bool {
        self.effective_motion_plugin_enabled()
            && self.motion_settings.preset != MotionPreset::Off
            && self.motion_settings.reduced_motion_mode == ReducedMotionMode::FollowSystem
            && self.core_reduce_motion.unwrap_or(self.os_reduce_motion)
    }

    /// Updates the detected OS reduced-motion state. Returns `true` if the value changed.
    pub fn set_os_reduce_motion(&mut self, reduced: bool) -> bool {
        if self.os_reduce_motion == reduced {
            return false;
        }
        self.os_reduce_motion = reduced;
        true
    }

    /// Selects a [`MotionPreset`] live inside OOBE, marking settings for persistence.
    pub fn set_motion_preset(&mut self, preset: MotionPreset) -> MotionPolicy {
        self.motion_settings.apply_preset(preset);
        self.motion_modified = true;

        // If the user explicitly picks an animated preset while OS/Core reduced motion is on,
        // override system reduced-motion so their choice previews immediately.
        if preset != MotionPreset::Off && self.core_reduce_motion.unwrap_or(self.os_reduce_motion) {
            self.motion_settings.reduced_motion_mode = ReducedMotionMode::IgnoreSystem;
        }

        // If `pawsh.motion` was toggled off in Step 3 and the user explicitly chooses an
        // animated preset via the motion control, re-enable it cleanly.
        if preset != MotionPreset::Off
            && self.motion_plugin_enabled
            && self.plugins.iter().any(|p| p.id == "pawsh.motion")
        {
            self.enabled_plugins
                .insert("pawsh.motion".to_string(), true);
        }

        self.effective_motion_policy()
    }

    /// Cycles the quick header motion pill (`Balanced -> LowEnd -> Off -> Ultra -> Balanced`).
    pub fn cycle_motion_preset(&mut self) -> MotionPolicy {
        let next = next_oobe_quick_motion_preset(self.effective_motion_preset());
        self.set_motion_preset(next)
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
            && !base.high_contrast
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
            motion_settings: self.motion_modified.then(|| self.motion_settings.clamped()),
            cloud_sync_available: self.show_cloud_sync_onboarding(),
            cloud_sync_auto_sync: self.show_cloud_sync_onboarding() && self.cloud_sync_auto_sync,
            cloud_sync_debounce_secs: self
                .cloud_sync_debounce_secs
                .clamp(OOBE_AUTO_SYNC_MIN_SECS, OOBE_AUTO_SYNC_MAX_SECS),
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
            system_high_contrast: SystemHighContrast::inactive(),
            initial_use_system_accent: false,
            themes: default_theme_options(),
            plugins: Some(full_catalog_plugin_options()),
            initial_cursor_blink_style: CursorBlinkStyle::StepBlink,
            initial_motion_settings: MotionSettings::from_preset(MotionPreset::Balanced),
            motion_plugin_enabled: true,
            core_reduce_motion: None,
            os_reduce_motion: false,
            ..OobeLaunchConfig::default()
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
        assert_eq!(state.plugins.len(), 37);

        // Initialized to Recommended (19 core-polish & productivity plugins, not cluttered)
        assert_eq!(state.active_preset(), Some(OobePresetBundle::Recommended));
        assert_eq!(state.enabled_plugin_count(), 19);
        assert!(state.is_plugin_enabled("pawsh.themes"));
        assert!(state.is_plugin_enabled("pawsh.command_palette"));
        assert!(state.is_plugin_enabled("pawsh.ssh"));
        assert!(state.is_plugin_enabled("pawsh.tabs"));
        assert!(state.is_plugin_enabled("pawsh.search"));
        assert!(state.is_plugin_enabled("pawsh.minimap"));
        assert!(state.is_plugin_enabled("pawsh.notifications"));
        assert!(state.is_plugin_enabled("pawsh.quick_launch"));
        assert!(state.is_plugin_enabled("pawsh.history"));
        assert!(state.is_plugin_enabled("pawsh.shortcuts_hud"));
        assert!(state.is_plugin_enabled("pawsh.cloud_sync"));
        assert!(state.is_plugin_enabled("pawsh.snippets"));
        assert!(!state.is_plugin_enabled("pawsh.broadcast"));
        assert!(!state.is_plugin_enabled("pawsh.telemetry"));
        assert!(!state.is_plugin_enabled("pawsh.triggers"));
        assert!(!state.is_plugin_enabled("pawsh.recorder"));
        assert!(!state.is_plugin_enabled("pawsh.ai"));
        assert!(!state.is_plugin_enabled("pawsh.containers"));
        assert!(!state.is_plugin_enabled("pawsh.mosh"));
        assert!(!state.is_plugin_enabled("pawsh.serial"));
        assert!(!state.is_plugin_enabled("pawsh.telnet"));
        assert!(!state.is_plugin_enabled("pawsh.vnc"));
        assert!(!state.is_plugin_enabled("pawsh.rdp"));
        assert!(!state.is_plugin_enabled("pawsh.mux"));
        assert!(!state.is_plugin_enabled("pawsh.external_runtime"));

        let ai_opt = state
            .plugins
            .iter()
            .find(|p| p.id == "pawsh.ai")
            .expect("pawsh.ai in catalog");
        assert!(!ai_opt.default_enabled);

        // FullSuite enables all 37
        state.apply_preset(OobePresetBundle::FullSuite);
        assert_eq!(state.active_preset(), Some(OobePresetBundle::FullSuite));
        assert_eq!(state.enabled_plugin_count(), 37);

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
        assert_eq!(state.enabled_plugin_count(), 37);
        assert_eq!(state.active_preset(), Some(OobePresetBundle::FullSuite));
    }

    #[test]
    fn full_catalog_has_unique_ids_and_all_i18n_keys_resolve_in_en_and_zh() {
        use pawsh_core::{I18nRegistry, PluginId};
        use std::collections::HashSet;

        let catalog = full_catalog_plugin_options();
        let mut seen = HashSet::new();
        for plugin in &catalog {
            assert!(
                seen.insert(plugin.id.as_str()),
                "duplicate plugin ID in OOBE catalog: {}",
                plugin.id
            );
        }

        let reg = I18nRegistry::with_core_bundles(Locale::En);
        reg.register_bundles(
            &PluginId::new(crate::oobe::i18n::OOBE_I18N_OWNER),
            crate::oobe::i18n::OOBE_BUNDLES,
        );
        for locale in Locale::ALL {
            reg.set_locale(locale);
            for plugin in &catalog {
                for key in [&plugin.name_key, &plugin.desc_key] {
                    let resolved = reg.t(key);
                    assert_ne!(
                        resolved.as_ref(),
                        key.as_str(),
                        "missing OOBE translation for `{key}` in {locale:?}"
                    );
                }
                for tag_key in &plugin.feature_tags {
                    let resolved = reg.t(tag_key);
                    assert_ne!(
                        resolved.as_ref(),
                        tag_key.as_str(),
                        "missing OOBE tag translation for `{tag_key}` in {locale:?}"
                    );
                }
            }
        }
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
                reduce_motion: None,
                window_close_behavior: pawsh_config::WindowCloseBehavior::default(),
                active_sessions_display: pawsh_config::ActiveSessionsDisplay::default(),
                ui_scale: 1.0,
                ui_density: pawsh_config::UiDensity::default(),
                settings_layout_mode: pawsh_config::SettingsLayoutMode::default(),
                hidden_titlebar_buttons: Vec::new(),
                plugin_panel_docks: std::collections::BTreeMap::new(),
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

    #[test]
    fn motion_policy_resolution_honors_plugin_enabled_core_override_and_os_reduce_motion() {
        let balanced = MotionSettings::from_preset(MotionPreset::Balanced);
        let low_end = MotionSettings::from_preset(MotionPreset::LowEnd);

        // Disabled plugin (e.g. `--no-plugins` or `--no-default-features`) -> always instant.
        let p_disabled = resolve_oobe_motion_policy(&balanced, false, None, false);
        assert!(!p_disabled.enabled);
        assert!(p_disabled.effective_reduced_motion());
        assert_eq!(oobe_exit_duration(&p_disabled), Duration::ZERO);

        // Enabled plugin + Balanced + no OS reduce -> full springs, slides, stagger, 180ms*0.9 exit.
        let p_balanced = resolve_oobe_motion_policy(&balanced, true, None, false);
        assert!(p_balanced.enabled);
        assert!(p_balanced.should_animate_oobe_slide());
        assert!(p_balanced.allows_oobe_stagger());
        assert!(oobe_exit_duration(&p_balanced) > Duration::ZERO);

        // Low-End -> 30fps cap, fade-only (no OOBE slide/stagger), 0ms instant exit handoff.
        let p_low = resolve_oobe_motion_policy(&low_end, true, None, false);
        assert!(p_low.enabled);
        assert_eq!(p_low.max_fps(), Some(30.0));
        assert!(p_low.should_animate_page());
        assert!(!p_low.should_animate_oobe_slide());
        assert!(!p_low.allows_oobe_stagger());
        assert_eq!(oobe_exit_duration(&p_low), Duration::ZERO);

        // OS reduce motion active under FollowSystem -> instant.
        let p_os = resolve_oobe_motion_policy(&balanced, true, None, true);
        assert!(!p_os.enabled);
        assert!(p_os.effective_reduced_motion());

        // Core `ui.reduce_motion = Some(true)` overrides OS=false -> instant.
        let p_core_true = resolve_oobe_motion_policy(&balanced, true, Some(true), false);
        assert!(!p_core_true.enabled);

        // Core `ui.reduce_motion = Some(false)` overrides OS=true -> animated.
        let p_core_false = resolve_oobe_motion_policy(&balanced, true, Some(false), true);
        assert!(p_core_false.enabled);
    }

    #[test]
    fn motion_preset_changes_live_update_policy_and_persist_to_app_config() {
        let mut cfg = AppConfig::default();
        let mut seeded = MotionSettings::from_preset(MotionPreset::LowEnd);
        seeded.max_fps = Some(30);
        cfg.plugins
            .set_typed("pawsh.motion", &seeded)
            .expect("serialize seeded motion");

        let mut launch = OobeLaunchConfig::from_app_config(&cfg, ThemeTone::Dark);
        assert_eq!(launch.initial_motion_settings.preset, MotionPreset::LowEnd);
        assert_eq!(launch.initial_motion_settings.max_fps, Some(30));
        // Enable plugin explicitly for deterministic testing even under `--no-default-features`.
        launch.motion_plugin_enabled = true;
        launch.os_reduce_motion = false;
        launch.plugins = Some(full_catalog_plugin_options());

        let mut state = OobeState::new(launch);
        assert!(!state.motion_modified);
        assert_eq!(state.effective_motion_preset(), MotionPreset::LowEnd);
        assert!(state.build_result(false).motion_settings.is_none());

        // Cycling LowEnd -> Off immediately snaps policy to instant.
        let off_policy = state.cycle_motion_preset();
        assert!(state.motion_modified);
        assert_eq!(state.effective_motion_preset(), MotionPreset::Off);
        assert!(!off_policy.enabled);

        // Explicitly choosing LowEnd updates policy and persists to AppConfig on Finish.
        let low_policy = state.set_motion_preset(MotionPreset::LowEnd);
        assert!(low_policy.enabled);
        assert!(!low_policy.should_animate_oobe_slide());
        assert_eq!(low_policy.max_fps(), Some(30.0));

        // Toggling `pawsh.motion` off in Step 3 drops OOBE live policy to instant.
        assert_eq!(state.toggle_plugin("pawsh.motion"), Some(false));
        assert!(!state.effective_motion_policy().enabled);
        // Selecting Balanced re-enables `pawsh.motion` cleanly.
        let bal_policy = state.set_motion_preset(MotionPreset::Balanced);
        assert!(state.is_plugin_enabled("pawsh.motion"));
        assert!(bal_policy.should_animate_oobe_slide());

        // Persist through OobeResult::apply_to_app_config (and Skip leaves config untouched).
        let mut skipped_cfg = AppConfig::default();
        state
            .build_result(true)
            .apply_to_app_config(&mut skipped_cfg);
        assert!(skipped_cfg.plugins.raw_settings("pawsh.motion").is_none());

        let mut out_cfg = AppConfig::default();
        state.set_motion_preset(MotionPreset::LowEnd);
        state.build_result(false).apply_to_app_config(&mut out_cfg);
        let saved: MotionSettings = out_cfg.plugins.get_typed("pawsh.motion");
        assert!(out_cfg.plugins.raw_settings("pawsh.motion").is_some());
        assert_eq!(saved.preset, MotionPreset::LowEnd);
        assert_eq!(saved.max_fps, Some(30));
        assert!(saved.oobe_simplified);
    }

    #[test]
    fn motion_cli_overrides_respect_no_plugins_disable_plugin_and_preset_flags() {
        let mut launch = OobeLaunchConfig {
            motion_plugin_enabled: true,
            ..OobeLaunchConfig::default()
        };
        launch.apply_cli_motion_overrides(
            false,
            &[],
            &[],
            &[("--motion-preset".into(), Some("low_end".into()))],
        );
        assert!(launch.motion_plugin_enabled);
        assert_eq!(launch.initial_motion_settings.preset, MotionPreset::LowEnd);

        launch.apply_cli_motion_overrides(false, &[], &[], &[("--reduce-motion".into(), None)]);
        assert_eq!(
            launch.initial_motion_settings.reduced_motion_mode,
            ReducedMotionMode::AlwaysReduce
        );

        launch.apply_cli_motion_overrides(false, &[], &["pawsh.motion".into()], &[]);
        assert!(!launch.motion_plugin_enabled);

        let mut launch2 = OobeLaunchConfig {
            motion_plugin_enabled: true,
            ..OobeLaunchConfig::default()
        };
        launch2.apply_cli_motion_overrides(true, &[], &[], &[]);
        assert!(!launch2.motion_plugin_enabled);
    }

    #[test]
    fn oobe_exit_guard_prevents_double_launch_and_respects_preset_durations() {
        let mut guard = OobeExitGuard::new();
        assert!(!guard.is_exiting_or_done());
        assert!(guard.try_begin(false));
        assert!(guard.is_exiting_or_done());
        assert_eq!(guard.pending_skipped(), Some(false));

        // Rapid double-click or Escape while exiting is rejected.
        assert!(!guard.try_begin(false));
        assert!(!guard.try_begin(true));

        // Completes strictly once.
        assert_eq!(guard.try_complete(), Some(false));
        assert_eq!(guard.try_complete(), None);
        assert!(!guard.try_begin(true));

        // Exit durations degrade cleanly to 0ms on LowEnd / Minimal / Off.
        assert!(oobe_exit_duration(&MotionPolicy::ultra()) >= Duration::from_millis(150));
        assert!(oobe_exit_duration(&MotionPolicy::balanced()) >= Duration::from_millis(120));
        assert_eq!(oobe_exit_duration(&MotionPolicy::low_end()), Duration::ZERO);
        assert_eq!(oobe_exit_duration(&MotionPolicy::minimal()), Duration::ZERO);
        assert_eq!(oobe_exit_duration(&MotionPolicy::instant()), Duration::ZERO);
    }

    #[test]
    fn directional_page_transition_controller_tracks_oobe_steps_and_low_end_degradation() {
        use pawsh_ui::motion::{PageTransitionController, TransitionDirection};
        use std::time::Instant;

        let t0 = Instant::now();
        let balanced = MotionPolicy::balanced();
        let low_end = MotionPolicy::low_end();
        let off = MotionPolicy::instant();

        // 1. Balanced: directional horizontal slide + outgoing layer + clean rapid retarget.
        let mut ctrl = PageTransitionController::new(OobeStep::Language);
        ctrl.transition_to(
            OobeStep::ThemeAndColors,
            TransitionDirection::from_indices(
                OobeStep::Language.index(),
                OobeStep::ThemeAndColors.index(),
            ),
            &balanced,
            t0,
        );
        assert_eq!(*ctrl.current(), OobeStep::ThemeAndColors);
        assert_eq!(ctrl.outgoing(), Some(&OobeStep::Language));
        assert_eq!(ctrl.direction(), TransitionDirection::Forward);
        assert!(ctrl.incoming_offset(36.0, &balanced) > 0.0);

        // Mid-flight advance, then rapid backward click cleanly bumps epoch and flips direction.
        ctrl.advance_to(t0 + Duration::from_millis(50));
        assert!(ctrl.outgoing_offset(36.0, &balanced) < 0.0);
        let prev_epoch = ctrl.epoch();
        ctrl.transition_to(
            OobeStep::Language,
            TransitionDirection::Backward,
            &balanced,
            t0 + Duration::from_millis(50),
        );
        assert!(ctrl.epoch() > prev_epoch);
        assert_eq!(ctrl.direction(), TransitionDirection::Backward);
        assert_eq!(ctrl.outgoing(), Some(&OobeStep::ThemeAndColors));
        assert!(ctrl.incoming_offset(36.0, &balanced) < 0.0);

        // Settles cleanly across realistic frame ticks and drops outgoing layer.
        for frame in 1..=60 {
            ctrl.advance_to(t0 + Duration::from_millis(50 + frame * 16));
        }
        assert!(!ctrl.is_transitioning());
        assert!(ctrl.outgoing().is_none());

        // 2. LowEnd: animates opacity crossfade with zero horizontal slide travel.
        let mut low_ctrl = PageTransitionController::new(OobeStep::Language);
        low_ctrl.transition_to(
            OobeStep::Plugins,
            TransitionDirection::Forward,
            &low_end,
            t0,
        );
        assert!(low_ctrl.is_transitioning());
        assert_eq!(low_ctrl.outgoing(), Some(&OobeStep::Language));
        assert_eq!(low_ctrl.incoming_offset(36.0, &low_end), 0.0);
        assert_eq!(low_ctrl.outgoing_offset(36.0, &low_end), 0.0);

        // 3. Off: instant swap with zero outgoing layer and zero transition state.
        let mut off_ctrl = PageTransitionController::new(OobeStep::Language);
        off_ctrl.transition_to(OobeStep::Ready, TransitionDirection::Forward, &off, t0);
        assert!(!off_ctrl.is_transitioning());
        assert!(off_ctrl.outgoing().is_none());
        assert_eq!(*off_ctrl.current(), OobeStep::Ready);
    }

    #[test]
    fn oobe_seeds_high_contrast_themes_when_system_high_contrast_is_active() {
        let hc_dark_launch = OobeLaunchConfig {
            system_high_contrast: SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Dark),
            },
            ..OobeLaunchConfig::default()
        };
        let state_dark = OobeState::new(hc_dark_launch);
        assert_eq!(state_dark.system_tone, ThemeTone::Dark);
        assert!(
            state_dark
                .find_theme(&state_dark.dark_theme_id)
                .is_some_and(|t| t.palette.high_contrast)
        );
        assert!(
            state_dark
                .find_theme(&state_dark.light_theme_id)
                .is_some_and(|t| t.palette.high_contrast)
        );
        assert!(state_dark.preview_palette().high_contrast);

        let hc_light_launch = OobeLaunchConfig {
            system_tone: ThemeTone::Dark,
            system_high_contrast: SystemHighContrast {
                active: true,
                preferred_tone: Some(ThemeTone::Light),
            },
            ..OobeLaunchConfig::default()
        };
        let state_light = OobeState::new(hc_light_launch);
        assert_eq!(state_light.system_tone, ThemeTone::Light);
        assert!(state_light.preview_palette().high_contrast);
        assert!(state_light.preview_palette().is_light);

        // Inactive OS HC prefers non-HC defaults even if HC themes exist in catalog.
        let normal_state = OobeState::new(OobeLaunchConfig::default());
        assert!(
            normal_state
                .find_theme(&normal_state.dark_theme_id)
                .is_some_and(|t| !t.palette.high_contrast)
        );
        assert!(
            normal_state
                .find_theme(&normal_state.light_theme_id)
                .is_some_and(|t| !t.palette.high_contrast)
        );
    }

    #[test]
    fn oobe_cloud_sync_auto_sync_is_opt_in_default_false_clamps_interval_and_hides_when_absent() {
        // 1. Default OOBE state with Cloud Sync available MUST default to opt-in `false` & `60s`.
        let mut launch = OobeLaunchConfig {
            plugins: Some(full_catalog_plugin_options()),
            ..OobeLaunchConfig::default()
        };
        assert!(!launch.initial_cloud_sync_auto_sync);
        assert_eq!(
            launch.initial_cloud_sync_debounce_secs,
            OOBE_AUTO_SYNC_DEFAULT_SECS
        );

        let mut state = OobeState::new(launch.clone());
        assert!(state.show_cloud_sync_onboarding());
        assert!(!state.cloud_sync_auto_sync);
        assert_eq!(state.cloud_sync_debounce_secs, OOBE_AUTO_SYNC_DEFAULT_SECS);

        // Default Finish with opt-in still false persists `auto_sync = false` & `60s`.
        let default_res = state.build_result(false);
        assert!(default_res.cloud_sync_available);
        assert!(!default_res.cloud_sync_auto_sync);
        let mut default_cfg = AppConfig::default();
        default_res.apply_to_app_config(&mut default_cfg);
        assert_eq!(
            default_cfg
                .plugins
                .raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID)
                .and_then(|v| v.get("auto_sync"))
                .and_then(toml::Value::as_bool),
            Some(false)
        );

        // 2. Opting in & selecting debounce clamps to `15..=3600s` and persists cleanly on Finish.
        assert!(state.toggle_cloud_sync_auto_sync());
        assert!(state.cloud_sync_auto_sync);
        assert_eq!(
            state.set_cloud_sync_debounce_secs(5),
            OOBE_AUTO_SYNC_MIN_SECS
        );
        assert_eq!(
            state.set_cloud_sync_debounce_secs(9_999),
            OOBE_AUTO_SYNC_MAX_SECS
        );
        assert_eq!(state.set_cloud_sync_debounce_secs(300), 300);

        // Skip MUST leave AppConfig untouched even if modified during onboarding!
        let mut skipped_cfg = AppConfig::default();
        state
            .build_result(true)
            .apply_to_app_config(&mut skipped_cfg);
        assert!(
            skipped_cfg
                .plugins
                .raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID)
                .is_none()
        );

        // Finish persists `auto_sync = true` and `auto_sync_debounce_secs = 300` without touching other keys!
        let mut persisted_cfg = AppConfig::default();
        persisted_cfg.plugins.set_raw(
            OOBE_CLOUD_SYNC_PLUGIN_ID,
            toml::toml! {
                provider = "local_folder"
                folder_path = "/tmp/vault"
            }
            .into(),
        );
        state
            .build_result(false)
            .apply_to_app_config(&mut persisted_cfg);
        let cs_tbl = persisted_cfg
            .plugins
            .raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID)
            .and_then(toml::Value::as_table)
            .expect("cloud sync settings table persisted");
        assert_eq!(
            cs_tbl.get("auto_sync").and_then(toml::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            cs_tbl
                .get("auto_sync_debounce_secs")
                .and_then(toml::Value::as_integer),
            Some(300)
        );
        assert_eq!(
            cs_tbl.get("provider").and_then(toml::Value::as_str),
            Some("local_folder"),
            "OOBE auto-sync update must preserve existing Cloud Sync settings!"
        );

        // 3. Disabling `pawsh.cloud_sync` in Step 3 hides the onboarding card & skips persisting.
        assert_eq!(state.toggle_plugin(OOBE_CLOUD_SYNC_PLUGIN_ID), Some(false));
        assert!(!state.show_cloud_sync_onboarding());
        let disabled_res = state.build_result(false);
        assert!(!disabled_res.cloud_sync_available);
        assert!(!disabled_res.cloud_sync_auto_sync);
        let mut disabled_cfg = AppConfig::default();
        disabled_res.apply_to_app_config(&mut disabled_cfg);
        assert!(
            disabled_cfg
                .plugins
                .raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID)
                .is_none()
        );

        // 4. Absent `pawsh.cloud_sync` (`--no-default-features` / empty plugins) cleanly hides card!
        launch.plugins = Some(Vec::new());
        let core_only = OobeState::new(launch);
        assert!(!core_only.show_cloud_sync_onboarding());
        let core_res = core_only.build_result(false);
        assert!(!core_res.cloud_sync_available);
        assert!(!core_res.cloud_sync_auto_sync);
        let mut core_cfg = AppConfig::default();
        core_res.apply_to_app_config(&mut core_cfg);
        assert!(
            core_cfg
                .plugins
                .raw_settings(OOBE_CLOUD_SYNC_PLUGIN_ID)
                .is_none()
        );
    }
}
