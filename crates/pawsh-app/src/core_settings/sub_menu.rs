//! macOS System Settings-style secondary sub-menu navigation for Core's Preferences modal.
//!
//! When [`SettingsLayoutMode::SubMenu`] is active, multi-section built-in categories
//! (`Terminal`, `Workspace & Window`, `Plugins`, and `About`) open on a clean grouped list of
//! clickable topic rows (tinted icon badge, title, concise description, live status badge, and
//! right chevron `>`). Selecting a row drills into that sub-section with a native `< Category`
//! back button and clickable breadcrumb trail, while single-view categories (`Keybindings` and
//! plugin-contributed settings tabs) continue rendering directly with zero extra clicks.

use crate::core_settings::{
    AboutSettingsCategory, CorePluginsAction, CorePluginsCallback, CoreSettingsSearchAction,
    CoreSettingsSearchCallback, CoreUpdateCallback, CoreWorkspaceAction, CoreWorkspaceCallback,
    PluginBrowserAction, PluginsManagerTabMode, TAB_ABOUT, TAB_PLUGINS, TAB_TERMINAL, TAB_UPDATES,
    TAB_WORKSPACE, TerminalSettingsCategory, WorkspaceSettingsCategory, about_tab,
    resolve_about_nav_badge,
    search::{SettingsHighlightTarget, SettingsNavCells},
};
use crate::i18n::{AppSettingsKey, ExternalPluginKey};
use crate::updater::{UpdateSnapshot, UpdateStatus};
use gpui_kit::{
    AnyElement, Bounds, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Pixels, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Card, ComponentTheme, ControlSize, Divider, GroupRowPosition,
    Icon, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingsGroup, SettingsNavRow, Tone,
};
use pawsh_config::{
    AudioBellMode, CURRENT_CONFIG_VERSION, LogConfig, QuakeEdge, SettingsLayoutMode,
    ShellIntegrationMode, TerminalSettings, UiSettings, UpdateChannel, UpdateSettings,
    WindowSettings, WindowStartupSizeMode, WorkspaceSettings,
};
use pawsh_core::{I18nSnapshot, LogLevel};
use pawsh_motion::{MotionPolicy, lerp_hsla, with_hover_motion};
use pawsh_plugin_api::SettingsSubSectionDescriptor;
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{I18nUiExt, WhenExt, looks_like_i18n_key, settings_badge_tone_to_tone, ui_rem};
use rustc_hash::FxHasher;
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

/// Focused sub-section drilled into while Preferences uses [`SettingsLayoutMode::SubMenu`].
///
/// Invariant: `Terminal`, `Workspace`, and `About` variants never wrap their `::All` catch-all
/// variant (and `About` never wraps `::Info`, whose build summary & links live directly on
/// About Level 1); use the smart constructors ([`Self::terminal`], [`Self::workspace`],
/// [`Self::about`], [`Self::plugin`]) to build them safely.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SettingsSubSection {
    Terminal(TerminalSettingsCategory),
    Workspace(WorkspaceSettingsCategory),
    Plugins(PluginsManagerTabMode),
    About(AboutSettingsCategory),
    Plugin { tab_id: Arc<str>, sub_id: Arc<str> },
}

impl SettingsSubSection {
    /// Constructs a `Terminal` sub-section, returning `None` for [`TerminalSettingsCategory::All`].
    #[inline]
    #[must_use]
    pub const fn terminal(cat: TerminalSettingsCategory) -> Option<Self> {
        match cat {
            TerminalSettingsCategory::All => None,
            other => Some(Self::Terminal(other)),
        }
    }

    /// Constructs a `Workspace` sub-section, returning `None` for [`WorkspaceSettingsCategory::All`].
    #[inline]
    #[must_use]
    pub const fn workspace(cat: WorkspaceSettingsCategory) -> Option<Self> {
        match cat {
            WorkspaceSettingsCategory::All => None,
            other => Some(Self::Workspace(other)),
        }
    }

    /// Constructs a `Plugins` sub-section (`Built-in` vs `External`).
    #[inline]
    #[must_use]
    pub const fn plugins(mode: PluginsManagerTabMode) -> Self {
        Self::Plugins(mode)
    }

    /// Constructs an `About` sub-section, returning `None` for [`AboutSettingsCategory::All`] and
    /// [`AboutSettingsCategory::Info`] (which renders directly on About Level 1).
    #[inline]
    #[must_use]
    pub const fn about(cat: AboutSettingsCategory) -> Option<Self> {
        match cat {
            AboutSettingsCategory::All | AboutSettingsCategory::Info => None,
            other => Some(Self::About(other)),
        }
    }

    /// Constructs a plugin-contributed sub-section for `tab_id` / `sub_id`.
    #[inline]
    #[must_use]
    pub fn plugin(tab_id: impl Into<Arc<str>>, sub_id: impl Into<Arc<str>>) -> Self {
        Self::Plugin {
            tab_id: tab_id.into(),
            sub_id: sub_id.into(),
        }
    }

    /// Canonical parent tab slug that owns this sub-section.
    #[inline]
    #[must_use]
    pub fn tab_id(&self) -> &str {
        match self {
            Self::Terminal(_) => TAB_TERMINAL,
            Self::Workspace(_) => TAB_WORKSPACE,
            Self::Plugins(_) => TAB_PLUGINS,
            Self::About(_) => TAB_ABOUT,
            Self::Plugin { tab_id, .. } => tab_id.as_ref(),
        }
    }

    /// Returns `true` when this sub-section belongs to `tab_id` (handling `updates` -> `about`).
    #[inline]
    #[must_use]
    pub fn matches_tab(&self, tab_id: &str) -> bool {
        let normalized = if tab_id == TAB_UPDATES {
            TAB_ABOUT
        } else {
            tab_id
        };
        self.tab_id() == normalized
    }

    /// Stable slug used in element IDs, `WorkspaceRenderView::active_settings_sub_section`, and tests.
    #[inline]
    #[must_use]
    pub fn slug(&self) -> &str {
        match self {
            Self::Terminal(cat) => cat.slug(),
            Self::Workspace(cat) => cat.slug(),
            Self::Plugins(PluginsManagerTabMode::Builtin) => "builtin",
            Self::Plugins(PluginsManagerTabMode::External) => "external",
            Self::About(cat) => cat.slug(),
            Self::Plugin { sub_id, .. } => sub_id.as_ref(),
        }
    }

    /// Leading icon representing this sub-section.
    #[inline]
    #[must_use]
    pub fn icon(&self) -> IconName {
        match self {
            Self::Terminal(cat) => cat.icon(),
            Self::Workspace(cat) => cat.icon(),
            Self::Plugins(PluginsManagerTabMode::Builtin) => IconName::Puzzle,
            Self::Plugins(PluginsManagerTabMode::External) => IconName::Package,
            Self::About(cat) => cat.icon(),
            Self::Plugin { .. } => IconName::Sliders,
        }
    }

    /// Localized title displayed on the sub-menu row and drilled-in page header.
    #[must_use]
    pub fn title(&self, i18n: &I18nSnapshot) -> SharedString {
        match self {
            Self::Terminal(cat) => i18n.msg_shared(cat.label_key()),
            Self::Workspace(cat) => i18n.msg_shared(cat.label_key()),
            Self::Plugins(PluginsManagerTabMode::Builtin) => {
                i18n.msg_shared(ExternalPluginKey::PluginsModeBuiltin)
            }
            Self::Plugins(PluginsManagerTabMode::External) => {
                i18n.msg_shared(ExternalPluginKey::PluginsModeExternal)
            }
            Self::About(cat) => i18n.msg_shared(cat.label_key()),
            Self::Plugin { sub_id, .. } => SharedString::from(sub_id.as_ref().to_string()),
        }
    }

    /// Localized description displayed below the title in the sub-menu row and drilled-in header.
    #[must_use]
    pub fn description(&self, i18n: &I18nSnapshot) -> SharedString {
        let key = match self {
            Self::Terminal(TerminalSettingsCategory::General) => AppSettingsKey::TermCatGeneralDesc,
            Self::Terminal(TerminalSettingsCategory::Display) => AppSettingsKey::TermCatDisplayDesc,
            Self::Terminal(TerminalSettingsCategory::Input) => AppSettingsKey::TermCatInputDesc,
            Self::Terminal(TerminalSettingsCategory::History) => AppSettingsKey::TermCatHistoryDesc,
            Self::Terminal(TerminalSettingsCategory::System | TerminalSettingsCategory::All) => {
                AppSettingsKey::TermCatSystemDesc
            }
            Self::Workspace(WorkspaceSettingsCategory::Interface) => {
                AppSettingsKey::WsCatInterfaceDesc
            }
            Self::Workspace(WorkspaceSettingsCategory::Window) => AppSettingsKey::WsCatWindowDesc,
            Self::Workspace(WorkspaceSettingsCategory::Quake | WorkspaceSettingsCategory::All) => {
                AppSettingsKey::WsCatQuakeDesc
            }
            Self::Plugins(PluginsManagerTabMode::Builtin) => AppSettingsKey::PluginsSubBuiltinDesc,
            Self::Plugins(PluginsManagerTabMode::External) => {
                AppSettingsKey::PluginsSubExternalDesc
            }
            Self::About(
                AboutSettingsCategory::Updates
                | AboutSettingsCategory::Info
                | AboutSettingsCategory::All,
            ) => AppSettingsKey::AboutCatUpdatesDesc,
            Self::About(AboutSettingsCategory::Backup) => AppSettingsKey::AboutCatBackupDesc,
            Self::Plugin { .. } => return SharedString::new_static(""),
        };
        i18n.msg_shared(key)
    }

    /// Returns `true` when `anchor_id` renders inside this sub-section.
    #[inline]
    #[must_use]
    pub fn includes_anchor(&self, anchor_id: &str) -> bool {
        match self {
            Self::Terminal(cat) => cat.includes_anchor(anchor_id),
            Self::Workspace(cat) => cat.includes_anchor(anchor_id),
            Self::About(cat) => {
                // Hero, build_info, and links live on About Level 1 overview in Sub-menu mode.
                if matches!(anchor_id, "hero" | "build_info" | "links") {
                    false
                } else {
                    cat.includes_anchor(anchor_id)
                }
            }
            Self::Plugins(_) => true,
            Self::Plugin { sub_id, .. } => sub_id.as_ref() == anchor_id,
        }
    }

    /// Maps a Core Settings Search jump target `(tab_id, anchor_id, has_sub_query)` to the exact
    /// sub-section to drill into when Preferences is in [`SettingsLayoutMode::SubMenu`].
    ///
    /// Overview-resident About anchors (`hero`, `build_info`, `links`) intentionally return `None`
    /// so they highlight cleanly on About Level 1 rather than drilling into a sub-section.
    #[must_use]
    pub fn for_search_target(
        tab_id: &str,
        anchor_id: Option<&str>,
        has_sub_query: bool,
    ) -> Option<Self> {
        match tab_id {
            TAB_TERMINAL => {
                anchor_id.and_then(|a| Self::terminal(TerminalSettingsCategory::for_anchor(a)))
            }
            TAB_WORKSPACE => {
                anchor_id.and_then(|a| Self::workspace(WorkspaceSettingsCategory::for_anchor(a)))
            }
            TAB_ABOUT | TAB_UPDATES => anchor_id.and_then(|a| match a {
                "hero" | "build_info" | "links" => None,
                other => Self::about(AboutSettingsCategory::for_anchor(other)),
            }),
            TAB_PLUGINS => has_sub_query.then_some(Self::Plugins(PluginsManagerTabMode::Builtin)),
            _ => None,
        }
    }

    /// Maps a Settings Search jump target into either a Core sub-section or a dynamic plugin
    /// [`SettingsSubSection::Plugin`] when `anchor_id` matches a registered plugin sub-section ID.
    #[must_use]
    pub fn for_search_target_with_plugins(
        tab_id: &str,
        anchor_id: Option<&str>,
        has_sub_query: bool,
        plugin_sub_sections: &[SettingsSubSectionDescriptor],
    ) -> Option<Self> {
        if let Some(core_sub) = Self::for_search_target(tab_id, anchor_id, has_sub_query) {
            return Some(core_sub);
        }
        let anchor = anchor_id?;
        if plugin_sub_sections.iter().any(|s| s.id == anchor) {
            return Some(Self::plugin(tab_id, anchor));
        }
        None
    }
}

/// Returns `true` when `tab_id` has multiple sub-sections and presents a secondary sub-menu in
/// [`SettingsLayoutMode::SubMenu`]. Single-view tabs (`Keybindings` and plugin settings tabs)
/// return `false` and render directly without an extra click.
#[inline]
#[must_use]
pub fn tab_has_sub_menu(tab_id: &str) -> bool {
    matches!(
        tab_id,
        TAB_TERMINAL | TAB_WORKSPACE | TAB_PLUGINS | TAB_ABOUT | TAB_UPDATES
    )
}

/// Descriptor for one clickable navigation row in a category's macOS-style sub-menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubMenuRowSpec {
    pub sub_section: SettingsSubSection,
    pub badge_text: Option<SharedString>,
    pub badge_tone: Tone,
}

/// Live context snapshot used to populate at-a-glance summaries & live badges on sub-menu overviews.
pub struct SubMenuOverviewContext<'a> {
    pub terminal_settings: &'a TerminalSettings,
    pub local_profiles: &'a LocalProfileCatalog,
    pub log_config: &'a LogConfig,
    pub ui_settings: &'a UiSettings,
    pub workspace_settings: &'a WorkspaceSettings,
    pub window_settings: &'a WindowSettings,
    pub active_plugins: usize,
    pub total_plugins: usize,
    pub faulted_plugins: usize,
    pub installed_external_plugins: usize,
    pub update_snapshot: &'a UpdateSnapshot,
    pub update_settings: &'a UpdateSettings,
}

fn format_scrollback_short(lines: usize) -> String {
    if lines >= 1_000 && lines.is_multiple_of(1_000) {
        format!("{}k", lines / 1_000)
    } else {
        lines.to_string()
    }
}

fn resolve_default_profile_label(
    terminal: &TerminalSettings,
    catalog: &LocalProfileCatalog,
    i18n: &I18nSnapshot,
) -> String {
    if let Some(ref pref) = terminal.default_profile {
        if let Some(prof) = catalog
            .profiles
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(pref))
        {
            return prof.name.clone();
        }
        return pref.clone();
    }
    i18n.msg(AppSettingsKey::WorkingDirModeProfileDefault)
        .into_owned()
}

fn resolve_shell_integration_short(mode: ShellIntegrationMode, i18n: &I18nSnapshot) -> String {
    let key = match mode {
        ShellIntegrationMode::Auto => AppSettingsKey::ShellIntegrationModeAuto,
        ShellIntegrationMode::Manual => AppSettingsKey::ShellIntegrationModeManual,
        ShellIntegrationMode::Off => AppSettingsKey::ShellIntegrationModeOff,
    };
    i18n.msg(key).into_owned()
}

fn resolve_primary_font_name(terminal: &TerminalSettings) -> String {
    terminal
        .font_chain()
        .into_iter()
        .next()
        .unwrap_or_else(|| "Monospace".to_string())
}

fn resolve_quake_summary(window_cfg: &WindowSettings, i18n: &I18nSnapshot) -> (SharedString, Tone) {
    if window_cfg.quake.enabled {
        let on_lbl = i18n.msg(AppSettingsKey::PrefsSubMenuStatusOn);
        let edge_key = match window_cfg.quake.edge {
            QuakeEdge::Top => AppSettingsKey::WorkspaceQuakeEdgeTop,
            QuakeEdge::Bottom => AppSettingsKey::WorkspaceQuakeEdgeBottom,
            QuakeEdge::Left => AppSettingsKey::WorkspaceQuakeEdgeLeft,
            QuakeEdge::Right => AppSettingsKey::WorkspaceQuakeEdgeRight,
        };
        let edge_lbl = i18n.msg(edge_key);
        (
            SharedString::from(format!(
                "{on_lbl} · {edge_lbl} {}%",
                window_cfg.quake.height_percent
            )),
            Tone::Success,
        )
    } else {
        (
            i18n.msg_shared(AppSettingsKey::PrefsSubMenuStatusOff),
            Tone::Neutral,
        )
    }
}

/// Builds the ordered list of sub-menu rows for `tab_id` (empty for single-view tabs).
#[must_use]
pub fn build_sub_menu_rows(
    tab_id: &str,
    ctx: &SubMenuOverviewContext<'_>,
    i18n: &I18nSnapshot,
) -> Vec<SubMenuRowSpec> {
    match tab_id {
        TAB_TERMINAL => {
            let profile_name =
                resolve_default_profile_label(ctx.terminal_settings, ctx.local_profiles, i18n);
            let shell_mode =
                resolve_shell_integration_short(ctx.terminal_settings.shell_integration, i18n);
            let general_badge = SharedString::from(format!("{profile_name} · {shell_mode}"));

            let primary_font = resolve_primary_font_name(ctx.terminal_settings);
            let display_badge = SharedString::from(format!(
                "{primary_font} · {:.0}px",
                ctx.terminal_settings.font_size.round()
            ));

            let has_sound = !matches!(ctx.terminal_settings.audio_bell, AudioBellMode::Off);
            let bell_key = match (ctx.terminal_settings.visual_bell, has_sound) {
                (true, true) => AppSettingsKey::TermBadgeBellBoth,
                (true, false) => AppSettingsKey::TermBadgeBellVisual,
                (false, true) => AppSettingsKey::TermBadgeBellSound,
                (false, false) => AppSettingsKey::TermBadgeBellOff,
            };
            let bell_label = i18n.msg(bell_key);
            let input_badge = if ctx.terminal_settings.paste_safety.confirm_multiline {
                SharedString::from(format!(
                    "{bell_label} · {}",
                    i18n.msg(AppSettingsKey::TermBadgePasteGuard)
                ))
            } else {
                SharedString::from(bell_label.into_owned())
            };

            let scrollback_short = format_scrollback_short(ctx.terminal_settings.scrollback_lines);
            let history_badge = SharedString::from(format!(
                "{scrollback_short} · {}",
                ctx.terminal_settings.effective_term()
            ));

            let (system_badge, system_tone) = if ctx.log_config.enabled {
                let level_key = match ctx.log_config.level {
                    LogLevel::Error => AppSettingsKey::LoggingLevelError,
                    LogLevel::Warn => AppSettingsKey::LoggingLevelWarn,
                    LogLevel::Info => AppSettingsKey::LoggingLevelInfo,
                    LogLevel::Debug => AppSettingsKey::LoggingLevelDebug,
                    LogLevel::Trace => AppSettingsKey::LoggingLevelTrace,
                };
                let tone = match ctx.log_config.level {
                    LogLevel::Debug | LogLevel::Trace => Tone::Warning,
                    _ => Tone::Neutral,
                };
                (Some(i18n.msg_shared(level_key)), tone)
            } else {
                (
                    Some(i18n.msg_shared(AppSettingsKey::TermBadgeLogOff)),
                    Tone::Neutral,
                )
            };

            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::General),
                    badge_text: Some(general_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::Display),
                    badge_text: Some(display_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::Input),
                    badge_text: Some(input_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::History),
                    badge_text: Some(history_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::System),
                    badge_text: system_badge,
                    badge_tone: system_tone,
                },
            ]
        }
        TAB_WORKSPACE => {
            let density_label = i18n.msg(if ctx.ui_settings.ui_density.is_compact() {
                AppSettingsKey::WorkspaceUiDensityCompact
            } else {
                AppSettingsKey::WorkspaceUiDensityComfortable
            });
            let interface_badge = SharedString::from(format!(
                "{}% · {density_label}",
                ctx.ui_settings.ui_scale_percent()
            ));

            let restore_label = i18n.msg(if ctx.workspace_settings.restore_workspace {
                AppSettingsKey::WsBadgeRestoreOn
            } else {
                AppSettingsKey::WsBadgeRestoreOff
            });
            let size_label = match ctx.window_settings.startup_size_mode {
                WindowStartupSizeMode::RememberLast => i18n
                    .msg(AppSettingsKey::WorkspaceStartupSizeModeRemember)
                    .into_owned(),
                WindowStartupSizeMode::Maximized => i18n
                    .msg(AppSettingsKey::WorkspaceStartupSizeModeMaximized)
                    .into_owned(),
                WindowStartupSizeMode::Custom => {
                    let clamped = ctx.window_settings.clamped();
                    format!("{}×{}", clamped.startup_width, clamped.startup_height)
                }
            };
            let window_badge = SharedString::from(format!("{restore_label} · {size_label}"));

            let (quake_badge, quake_tone) = resolve_quake_summary(ctx.window_settings, i18n);

            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(
                        WorkspaceSettingsCategory::Interface,
                    ),
                    badge_text: Some(interface_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(WorkspaceSettingsCategory::Window),
                    badge_text: Some(window_badge),
                    badge_tone: if ctx.workspace_settings.restore_workspace {
                        Tone::Accent
                    } else {
                        Tone::Neutral
                    },
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(WorkspaceSettingsCategory::Quake),
                    badge_text: Some(quake_badge),
                    badge_tone: quake_tone,
                },
            ]
        }
        TAB_PLUGINS => {
            let (builtin_badge, builtin_tone) = if ctx.total_plugins > 0 {
                let text = i18n.fmt_shared(AppSettingsKey::plugins_group_count(
                    ctx.active_plugins,
                    ctx.total_plugins,
                ));
                let tone = if ctx.faulted_plugins > 0 {
                    Tone::Danger
                } else if ctx.active_plugins > 0 {
                    Tone::Accent
                } else {
                    Tone::Neutral
                };
                (Some(text), tone)
            } else {
                (
                    Some(i18n.msg_shared(AppSettingsKey::PluginsOverviewCoreOnly)),
                    Tone::Neutral,
                )
            };
            let external_badge = Some(i18n.fmt_shared(
                AppSettingsKey::prefs_submenu_installed_count(ctx.installed_external_plugins),
            ));
            let external_tone = if ctx.installed_external_plugins > 0 {
                Tone::Accent
            } else {
                Tone::Neutral
            };
            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Plugins(PluginsManagerTabMode::Builtin),
                    badge_text: builtin_badge,
                    badge_tone: builtin_tone,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Plugins(PluginsManagerTabMode::External),
                    badge_text: external_badge,
                    badge_tone: external_tone,
                },
            ]
        }
        TAB_ABOUT | TAB_UPDATES => {
            let update_badge = resolve_about_nav_badge(ctx.update_snapshot, ctx.update_settings);
            let (updates_text, updates_tone) = if let Some(avail) = update_badge {
                if matches!(ctx.update_snapshot.status, UpdateStatus::ReadyToInstall(_)) {
                    (
                        Some(i18n.msg_shared(AppSettingsKey::UpdatesBadgeReady)),
                        Tone::Success,
                    )
                } else {
                    let version_clean = avail.trim_start_matches(['v', 'V']);
                    (
                        Some(
                            i18n.fmt_shared(AppSettingsKey::updates_badge_available(version_clean)),
                        ),
                        Tone::Accent,
                    )
                }
            } else {
                let ch_name = match ctx.update_settings.channel {
                    UpdateChannel::Stable => i18n.msg(AppSettingsKey::UpdatesChannelStable),
                    UpdateChannel::Prerelease => i18n.msg(AppSettingsKey::UpdatesChannelPrerelease),
                };
                let label = if ctx.update_settings.auto_check {
                    i18n.fmt_shared(AppSettingsKey::about_channel_auto(ch_name.as_ref()))
                } else {
                    i18n.fmt_shared(AppSettingsKey::about_channel_manual(ch_name.as_ref()))
                };
                (Some(label), Tone::Neutral)
            };
            let schema_badge =
                i18n.fmt_shared(AppSettingsKey::about_schema_badge(CURRENT_CONFIG_VERSION));
            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::About(AboutSettingsCategory::Updates),
                    badge_text: updates_text,
                    badge_tone: updates_tone,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::About(AboutSettingsCategory::Backup),
                    badge_text: Some(schema_badge),
                    badge_tone: Tone::Neutral,
                },
            ]
        }
        _ => Vec::new(),
    }
}

#[inline]
fn sub_menu_row_hash(tab_id: &str, sub_slug: &str) -> u64 {
    let mut hasher = FxHasher::default();
    tab_id.hash(&mut hasher);
    sub_slug.hash(&mut hasher);
    hasher.finish()
}

/// Renders the compact `Flat | Sub-menu` view-mode segmented switcher placed in the Settings
/// modal header so users can switch navigation styles with one click from anywhere in Preferences.
pub fn render_layout_mode_switcher(
    layout_mode: SettingsLayoutMode,
    disabled: bool,
    i18n: &I18nSnapshot,
    comp: &ComponentTheme,
    motion: MotionPolicy,
    on_workspace_action: &CoreWorkspaceCallback,
) -> AnyElement {
    let cb = Rc::clone(on_workspace_action);
    SegmentedControl::new(
        "settings-layout-mode-switcher",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::PrefsLayoutModeFlat))
                .icon(IconName::Layers)
                .tooltip(i18n.msg_shared(AppSettingsKey::PrefsLayoutModeFlatTip)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::PrefsLayoutModeSubMenu))
                .icon(IconName::ListTree)
                .tooltip(i18n.msg_shared(AppSettingsKey::PrefsLayoutModeSubMenuTip)),
        ],
        layout_mode.to_index(),
        comp,
    )
    .size(ControlSize::Xs)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        cb(
            CoreWorkspaceAction::SetSettingsLayoutMode(SettingsLayoutMode::from_index(idx)),
            window,
            cx,
        );
    })
    .into_any_element()
}

fn render_overview_summary_strip(
    items: &[(SharedString, SharedString, Option<Tone>)],
    theme: &ResolvedTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let mut row = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(10.0));
    for (label, value, badge_tone) in items {
        let mut cell = div()
            .flex_1()
            .min_w(ui_rem(112.0))
            .flex()
            .flex_col()
            .gap(ui_rem(2.0))
            .child(
                div()
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(label.clone()),
            );
        if let Some(tone) = badge_tone {
            cell = cell.child(
                div().flex().items_center().child(
                    Badge::new(value.clone(), comp)
                        .tone(*tone)
                        .size(ControlSize::Xs),
                ),
            );
        } else {
            cell = cell.child(
                div()
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(value.clone()),
            );
        }
        row = row.child(cell);
    }

    Card::new(comp)
        .padding(10.0)
        .radius(comp.radius_md)
        .motion(motion)
        .child(row)
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "Core overview header threads tab slug, overview context, highlight state, theme, motion, and callbacks"
)]
fn render_core_overview_header(
    tab_id: &str,
    ctx: &SubMenuOverviewContext<'_>,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_update_action: &CoreUpdateCallback,
    highlight_target: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
    on_search_action: Option<&CoreSettingsSearchCallback>,
) -> Option<AnyElement> {
    let comp = &theme.components;
    match tab_id {
        TAB_ABOUT | TAB_UPDATES => {
            let wrap = |anchor: &'static str, el: AnyElement| {
                crate::core_settings::search::wrap_highlighted_section(
                    anchor,
                    highlight_target,
                    content_scroll,
                    viewport_bounds,
                    pending_anchor_scroll,
                    i18n,
                    theme,
                    &motion,
                    on_search_action,
                    el,
                )
            };
            let hero = wrap(
                "hero",
                about_tab::render_hero_card(
                    ctx.update_snapshot,
                    ctx.update_settings,
                    i18n,
                    theme,
                    &motion,
                    on_update_action,
                ),
            );
            let build_summary = wrap(
                "build_info",
                about_tab::render_about_overview_build_summary(
                    ctx.update_snapshot,
                    ctx.update_settings,
                    ctx.active_plugins,
                    ctx.total_plugins,
                    i18n,
                    theme,
                    &motion,
                    on_update_action,
                ),
            );
            let links = wrap(
                "links",
                about_tab::render_links_row(
                    ctx.update_snapshot,
                    i18n,
                    theme,
                    &motion,
                    on_update_action,
                ),
            );
            Some(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(12.0))
                    .child(hero)
                    .child(build_summary)
                    .child(links)
                    .child(Divider::horizontal(comp))
                    .into_any_element(),
            )
        }
        TAB_TERMINAL => {
            let profile =
                resolve_default_profile_label(ctx.terminal_settings, ctx.local_profiles, i18n);
            let font = format!(
                "{} · {:.0}px",
                resolve_primary_font_name(ctx.terminal_settings),
                ctx.terminal_settings.font_size.round()
            );
            let scrollback_text = format_scrollback_short(ctx.terminal_settings.scrollback_lines);
            let scrollback = i18n.fmt_shared(AppSettingsKey::term_badge_scrollback_k(
                scrollback_text.as_str(),
            ));
            let shell_mode =
                resolve_shell_integration_short(ctx.terminal_settings.shell_integration, i18n);
            let items = [
                (
                    i18n.msg_shared(AppSettingsKey::TermOverviewProfile),
                    SharedString::from(profile),
                    None,
                ),
                (
                    i18n.msg_shared(AppSettingsKey::TermOverviewFont),
                    SharedString::from(font),
                    None,
                ),
                (
                    i18n.msg_shared(AppSettingsKey::TermOverviewScrollback),
                    scrollback,
                    None,
                ),
                (
                    i18n.msg_shared(AppSettingsKey::TermOverviewShell),
                    SharedString::from(shell_mode),
                    Some(
                        if ctx.terminal_settings.shell_integration == ShellIntegrationMode::Auto {
                            Tone::Accent
                        } else {
                            Tone::Neutral
                        },
                    ),
                ),
            ];
            Some(render_overview_summary_strip(&items, theme, motion))
        }
        TAB_WORKSPACE => {
            let locale_name = ctx.ui_settings.resolved_locale().native_name();
            let density_label = i18n.msg(if ctx.ui_settings.ui_density.is_compact() {
                AppSettingsKey::WorkspaceUiDensityCompact
            } else {
                AppSettingsKey::WorkspaceUiDensityComfortable
            });
            let scale_val = SharedString::from(format!(
                "{}% · {density_label}",
                ctx.ui_settings.ui_scale_percent()
            ));
            let restore_val = i18n.msg_shared(if ctx.workspace_settings.restore_workspace {
                AppSettingsKey::PrefsSubMenuStatusOn
            } else {
                AppSettingsKey::PrefsSubMenuStatusOff
            });
            let restore_tone = if ctx.workspace_settings.restore_workspace {
                Tone::Success
            } else {
                Tone::Neutral
            };
            let (quake_val, quake_tone) = resolve_quake_summary(ctx.window_settings, i18n);
            let items = [
                (
                    i18n.msg_shared(AppSettingsKey::WsOverviewLanguage),
                    SharedString::new_static(locale_name),
                    None,
                ),
                (
                    i18n.msg_shared(AppSettingsKey::WsOverviewScale),
                    scale_val,
                    None,
                ),
                (
                    i18n.msg_shared(AppSettingsKey::WsOverviewRestore),
                    restore_val,
                    Some(restore_tone),
                ),
                (
                    i18n.msg_shared(AppSettingsKey::WsOverviewQuake),
                    quake_val,
                    Some(quake_tone),
                ),
            ];
            Some(render_overview_summary_strip(&items, theme, motion))
        }
        TAB_PLUGINS => {
            let builtin_val = if ctx.total_plugins > 0 {
                i18n.fmt_shared(AppSettingsKey::plugins_group_count(
                    ctx.active_plugins,
                    ctx.total_plugins,
                ))
            } else {
                i18n.msg_shared(AppSettingsKey::PluginsOverviewCoreOnly)
            };
            let ext_val = i18n.fmt_shared(AppSettingsKey::prefs_submenu_installed_count(
                ctx.installed_external_plugins,
            ));
            let mut items = vec![
                (
                    i18n.msg_shared(AppSettingsKey::PluginsOverviewBuiltin),
                    builtin_val,
                    Some(if ctx.active_plugins > 0 {
                        Tone::Accent
                    } else {
                        Tone::Neutral
                    }),
                ),
                (
                    i18n.msg_shared(AppSettingsKey::PluginsOverviewExternal),
                    ext_val,
                    Some(if ctx.installed_external_plugins > 0 {
                        Tone::Accent
                    } else {
                        Tone::Neutral
                    }),
                ),
            ];
            if ctx.faulted_plugins > 0 {
                items.push((
                    i18n.msg_shared(AppSettingsKey::PluginsSection),
                    i18n.fmt_shared(AppSettingsKey::plugins_overview_faulted(
                        ctx.faulted_plugins,
                    )),
                    Some(Tone::Danger),
                ));
            }
            Some(render_overview_summary_strip(&items, theme, motion))
        }
        _ => None,
    }
}

/// Renders the macOS System Settings-style secondary sub-menu overview for Core multi-section tabs.
#[allow(
    clippy::too_many_arguments,
    reason = "sub-menu renderer threads overview context, navigation cells, highlight state, theme, motion, and callbacks"
)]
pub(crate) fn render_sub_menu_overview(
    tab_id: &str,
    ctx: &SubMenuOverviewContext<'_>,
    nav_cells: &SettingsNavCells,
    has_highlight: bool,
    disabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_search_action: &CoreSettingsSearchCallback,
    on_plugins_action: &CorePluginsCallback,
    on_update_action: &CoreUpdateCallback,
    highlight_target: Option<&SettingsHighlightTarget>,
    content_scroll: Option<&ScrollHandle>,
    viewport_bounds: Option<&Rc<Cell<Option<Bounds<Pixels>>>>>,
    pending_anchor_scroll: Option<&Rc<Cell<bool>>>,
) -> AnyElement {
    let comp = &theme.components;
    let rows = build_sub_menu_rows(tab_id, ctx, i18n);
    let row_count = rows.len();

    let mut group = SettingsGroup::new(comp).motion(motion);
    for (idx, spec) in rows.into_iter().enumerate() {
        let sub = spec.sub_section;
        let title = sub.title(i18n);
        let desc = sub.description(i18n);
        let id_hash = sub_menu_row_hash(tab_id, sub.slug());
        let position = GroupRowPosition::from_index(idx, row_count);

        let nav_click = nav_cells.clone();
        let search_cb = Rc::clone(on_search_action);
        let plugins_cb = Rc::clone(on_plugins_action);
        let click_sub = sub.clone();

        let mut row = SettingsNavRow::new(
            ElementId::from(("settings-submenu-row", id_hash)),
            title,
            comp,
        )
        .position(position)
        .icon(sub.icon())
        .description(desc)
        .disabled(disabled)
        .motion(motion)
        .on_click(move |window, cx| {
            nav_click.enter_sub_section(click_sub.clone());
            if let SettingsSubSection::Plugins(mode) = &click_sub {
                plugins_cb(
                    CorePluginsAction::Browser(PluginBrowserAction::SetMode(*mode)),
                    window,
                    cx,
                );
            }
            if has_highlight {
                search_cb(CoreSettingsSearchAction::ClearHighlight, window, cx);
            }
            window.refresh();
        });

        if let Some(badge_text) = spec.badge_text {
            row = row.badge(badge_text, spec.badge_tone);
        }

        group = group.child(row);
    }

    let overview_header = render_core_overview_header(
        tab_id,
        ctx,
        i18n,
        theme,
        motion,
        on_update_action,
        highlight_target,
        content_scroll,
        viewport_bounds,
        pending_anchor_scroll,
        Some(on_search_action),
    );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .when_some(overview_header, ParentElement::child)
        .child(group)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(4.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted.alpha(0.78))
                .child(i18n.msg_shared(AppSettingsKey::PrefsSubMenuHint)),
        )
        .into_any_element()
}

/// Resolves a plugin sub-section string that may be either an already-localized label or an i18n key.
#[inline]
pub(crate) fn resolve_plugin_sub_text(raw: &str, i18n: &I18nSnapshot) -> SharedString {
    if looks_like_i18n_key(raw) {
        i18n.tr_dyn(raw)
    } else {
        SharedString::from(raw.to_string())
    }
}

/// Renders the macOS System Settings-style secondary sub-menu overview for a plugin-contributed tab.
#[allow(
    clippy::too_many_arguments,
    reason = "plugin sub-menu renderer threads tab slug, descriptors, optional header, nav cells, theme, motion, and callback"
)]
pub(crate) fn render_plugin_sub_menu_overview(
    tab_id: &str,
    sub_sections: &[SettingsSubSectionDescriptor],
    overview_header: Option<AnyElement>,
    nav_cells: &SettingsNavCells,
    has_highlight: bool,
    disabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_search_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let comp = &theme.components;
    let row_count = sub_sections.len();
    let mut group = SettingsGroup::new(comp).motion(motion);

    for (idx, desc) in sub_sections.iter().enumerate() {
        let title = resolve_plugin_sub_text(&desc.title, i18n);
        let subtitle = if desc.description.trim().is_empty() {
            None
        } else {
            Some(resolve_plugin_sub_text(&desc.description, i18n))
        };
        let id_hash = sub_menu_row_hash(tab_id, &desc.id);
        let position = GroupRowPosition::from_index(idx, row_count);
        let click_sub = SettingsSubSection::plugin(tab_id, desc.id.as_str());
        let nav_click = nav_cells.clone();
        let search_cb = Rc::clone(on_search_action);

        let mut row = SettingsNavRow::new(
            ElementId::from(("settings-submenu-row", id_hash)),
            title,
            comp,
        )
        .position(position)
        .disabled(disabled)
        .motion(motion)
        .on_click(move |window, cx| {
            nav_click.enter_sub_section(click_sub.clone());
            if has_highlight {
                search_cb(CoreSettingsSearchAction::ClearHighlight, window, cx);
            }
            window.refresh();
        });

        if let Some(ref icon_path) = desc.icon_path {
            row = row.icon_path(icon_path.clone());
        } else {
            row = row.icon(IconName::Sliders);
        }
        if let Some(sub_text) = subtitle {
            row = row.description(sub_text);
        }
        if let Some(ref badge_raw) = desc.badge_text
            && !badge_raw.trim().is_empty()
        {
            row = row.badge(
                resolve_plugin_sub_text(badge_raw, i18n),
                settings_badge_tone_to_tone(desc.badge_tone),
            );
        }

        group = group.child(row);
    }

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
        .when_some(overview_header, ParentElement::child)
        .child(group)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(4.0))
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted.alpha(0.78))
                .child(i18n.msg_shared(AppSettingsKey::PrefsSubMenuHint)),
        )
        .into_any_element()
}

/// Renders the drilled-in macOS-style navigation bar with a `< Category` Back button and
/// interactive breadcrumb (`Group › Category › Sub-section`).
#[allow(
    clippy::too_many_arguments,
    reason = "drilled-in header bar threads labels, nav cells, disabled flag, theme, motion, and callback"
)]
pub(crate) fn render_sub_menu_back_bar(
    group_label: SharedString,
    parent_title: SharedString,
    sub_title: SharedString,
    nav_cells: &SettingsNavCells,
    disabled: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    on_search_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let comp = &theme.components;
    let back_tip = i18n.fmt_shared(AppSettingsKey::prefs_submenu_back_tip(
        parent_title.as_ref(),
    ));
    let back_shortcut = if cfg!(target_os = "macos") {
        "⌘["
    } else {
        "Alt+←"
    };

    let nav_btn = nav_cells.clone();
    let search_cb_btn = Rc::clone(on_search_action);
    let back_button = Button::new("settings-submenu-back-btn", parent_title.clone(), comp)
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Xs)
        .icon(IconName::ChevronLeft)
        .disabled(disabled)
        .tooltip_with_shortcut(back_tip, back_shortcut)
        .motion(motion)
        .on_click(move |window, cx| {
            nav_btn.exit_sub_section();
            search_cb_btn(CoreSettingsSearchAction::ExitSubSection, window, cx);
            window.refresh();
        });

    let nav_crumb = nav_cells.clone();
    let search_cb_crumb = Rc::clone(on_search_action);
    let muted = theme.text_muted;
    let hover_fg = theme.text;
    let parent_crumb = with_hover_motion(
        "settings-submenu-crumb-parent-hover",
        !disabled,
        &motion,
        move |hover_t| {
            div()
                .id("settings-submenu-crumb-parent")
                .role(gpui_kit::Role::Button)
                .text_size(ui_rem(10.5))
                .text_color(lerp_hsla(
                    muted.alpha(0.82),
                    hover_fg,
                    if disabled { 0.0 } else { hover_t },
                ))
                .whitespace_nowrap()
                .when(!disabled, |d| {
                    d.cursor_pointer().on_click(move |_, window, cx| {
                        nav_crumb.exit_sub_section();
                        search_cb_crumb(CoreSettingsSearchAction::ExitSubSection, window, cx);
                        window.refresh();
                    })
                })
                .child(parent_title)
        },
    );

    let breadcrumb = div()
        .flex_1()
        .min_w(ui_rem(0.0))
        .flex()
        .items_center()
        .gap(ui_rem(4.0))
        .overflow_hidden()
        .text_size(ui_rem(10.5))
        .text_color(theme.text_muted.alpha(0.75))
        .child(div().flex_shrink_0().whitespace_nowrap().child(group_label))
        .child(Icon::new(
            IconName::ChevronRight,
            10.0,
            theme.text_muted.alpha(0.55),
        ))
        .child(parent_crumb)
        .child(Icon::new(
            IconName::ChevronRight,
            10.0,
            theme.text_muted.alpha(0.55),
        ))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_color(theme.text_muted)
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .truncate()
                .child(sub_title),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .pb(ui_rem(2.0))
        .flex()
        .items_center()
        .gap(ui_rem(8.0))
        .child(div().flex_shrink_0().child(back_button))
        .child(breadcrumb)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_settings::{
        CoreSettingsSearchUiState, SettingsHighlightTarget, TAB_KEYBINDINGS,
    };
    use crate::i18n::test_snapshot_for_locale;
    use crate::updater::{DEFAULT_GITHUB_REPO, InstallKind, RuntimePlatform};
    use pawsh_core::Locale;

    fn sample_update_snapshot() -> UpdateSnapshot {
        UpdateSnapshot {
            current_version: "1.9.0".to_string(),
            platform: RuntimePlatform {
                os: "macos",
                arch: "arm64",
                target: "aarch64-apple-darwin",
            },
            install_kind: InstallKind::MacOsAppBundle,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            releases_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
            status: UpdateStatus::Idle,
            banner_dismissed_version: None,
            rollback_notice: None,
        }
    }

    #[test]
    fn sub_menu_eligibility_distinguishes_multi_section_and_single_view_tabs() {
        assert!(tab_has_sub_menu(TAB_TERMINAL));
        assert!(tab_has_sub_menu(TAB_WORKSPACE));
        assert!(tab_has_sub_menu(TAB_PLUGINS));
        assert!(tab_has_sub_menu(TAB_ABOUT));
        assert!(tab_has_sub_menu(TAB_UPDATES));

        // Single-view tabs render directly without an extra sub-menu click.
        assert!(!tab_has_sub_menu(TAB_KEYBINDINGS));
        assert!(!tab_has_sub_menu("themes"));
        assert!(!tab_has_sub_menu("ssh"));
        assert!(!tab_has_sub_menu("ai"));
    }

    #[test]
    fn smart_constructors_reject_all_catch_all_variants() {
        assert_eq!(
            SettingsSubSection::terminal(TerminalSettingsCategory::All),
            None
        );
        assert_eq!(
            SettingsSubSection::workspace(WorkspaceSettingsCategory::All),
            None
        );
        assert_eq!(SettingsSubSection::about(AboutSettingsCategory::All), None);
        assert_eq!(SettingsSubSection::about(AboutSettingsCategory::Info), None);

        let term_display = SettingsSubSection::terminal(TerminalSettingsCategory::Display).unwrap();
        assert_eq!(term_display.tab_id(), TAB_TERMINAL);
        assert!(term_display.matches_tab(TAB_TERMINAL));
        assert!(!term_display.matches_tab(TAB_WORKSPACE));

        let about_backup = SettingsSubSection::about(AboutSettingsCategory::Backup).unwrap();
        assert_eq!(about_backup.tab_id(), TAB_ABOUT);
        assert!(about_backup.matches_tab(TAB_ABOUT));
        assert!(about_backup.matches_tab(TAB_UPDATES));

        let plugin_sub = SettingsSubSection::plugin("ai", "agent_mcp");
        assert_eq!(plugin_sub.tab_id(), "ai");
        assert_eq!(plugin_sub.slug(), "agent_mcp");
        assert!(plugin_sub.matches_tab("ai"));
        assert!(plugin_sub.includes_anchor("agent_mcp"));
        assert!(!plugin_sub.includes_anchor("providers"));
    }

    #[test]
    fn search_target_routes_to_exact_sub_section_across_all_categories() {
        // Terminal anchors
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("profiles"), false),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::General
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("fonts"), false),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::Display
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("output_display"), false),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::Display
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("paste_safety"), false),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::Input
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("emulation"), false),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::History
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("logging"), false),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::System
            ))
        );

        // Workspace anchors (including moved Language & Close Behavior)
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("language"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Interface
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("ui_scale"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Interface
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("startup_size"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Window
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("window_modes"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Window
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("quake_layout"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Quake
            ))
        );

        // About & Updates alias anchors: Updates & Backup drill in; overview-resident hero/build_info/links stay on Level 1
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_ABOUT, Some("settings_management"), false),
            Some(SettingsSubSection::About(AboutSettingsCategory::Backup))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_UPDATES, Some("release_notes"), false),
            Some(SettingsSubSection::About(AboutSettingsCategory::Updates))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_ABOUT, Some("hero"), false),
            None
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_ABOUT, Some("build_info"), false),
            None
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_ABOUT, Some("links"), false),
            None
        );

        // Plugin sub-section routing
        let ai_subs = vec![SettingsSubSectionDescriptor {
            id: "agent_mcp".to_string(),
            title: "Agent Mode & MCP".to_string(),
            description: "MCP bridge".to_string(),
            icon_path: None,
            badge_text: None,
            badge_tone: pawsh_plugin_api::SettingsBadgeTone::Neutral,
            keywords: vec!["mcp".to_string()],
        }];
        assert_eq!(
            SettingsSubSection::for_search_target_with_plugins(
                "ai",
                Some("agent_mcp"),
                false,
                &ai_subs,
            ),
            Some(SettingsSubSection::plugin("ai", "agent_mcp"))
        );
        assert_eq!(
            SettingsSubSection::for_search_target_with_plugins(
                "ai",
                Some("unknown"),
                false,
                &ai_subs,
            ),
            None
        );

        // Plugins: specific plugin search hit drills into Built-in; tab overview stays at overview
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_PLUGINS, None, true),
            Some(SettingsSubSection::Plugins(PluginsManagerTabMode::Builtin))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_PLUGINS, None, false),
            None
        );

        // Single-view tabs never drill into a sub-section
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_KEYBINDINGS, None, true),
            None
        );
        assert_eq!(
            SettingsSubSection::for_search_target("themes", Some("theme_gallery"), false),
            None
        );
    }

    #[test]
    fn mode_switching_navigation_back_and_search_routing_state_machine() {
        let mut search_ui = CoreSettingsSearchUiState::default();

        // 1. Default Flat mode starts with All and no drilled sub-section.
        assert!(!search_ui.is_showing_sub_menu_overview(SettingsLayoutMode::Flat, TAB_TERMINAL));
        assert_eq!(search_ui.active_sub_section_for_tab(TAB_TERMINAL), None);

        // 2. Switching Flat (All) -> SubMenu opens the Terminal sub-menu overview immediately.
        search_ui.reconcile_for_layout_mode_change(TAB_TERMINAL, SettingsLayoutMode::SubMenu);
        assert!(search_ui.is_showing_sub_menu_overview(SettingsLayoutMode::SubMenu, TAB_TERMINAL));
        assert_eq!(search_ui.active_sub_section_for_tab(TAB_TERMINAL), None);

        // 3. Drilling into Terminal -> Fonts & Cursor leaves overview and syncs terminal_category.
        let sub_display = SettingsSubSection::Terminal(TerminalSettingsCategory::Display);
        search_ui.enter_sub_section(sub_display.clone());
        assert!(!search_ui.is_showing_sub_menu_overview(SettingsLayoutMode::SubMenu, TAB_TERMINAL));
        assert_eq!(
            search_ui.active_sub_section_for_tab(TAB_TERMINAL),
            Some(sub_display)
        );
        assert_eq!(
            search_ui.terminal_category.get(),
            TerminalSettingsCategory::Display
        );
        // Mismatched tab never sees another tab's sub-section.
        assert_eq!(search_ui.active_sub_section_for_tab(TAB_WORKSPACE), None);
        assert!(search_ui.is_showing_sub_menu_overview(SettingsLayoutMode::SubMenu, TAB_WORKSPACE));

        // 4. Clicking Back exits sub-section back to the Terminal overview.
        search_ui.exit_sub_section();
        assert!(search_ui.is_showing_sub_menu_overview(SettingsLayoutMode::SubMenu, TAB_TERMINAL));
        assert_eq!(search_ui.active_sub_section_for_tab(TAB_TERMINAL), None);

        // 5. Search result jump in SubMenu mode drills directly into exact sub-section.
        search_ui.route_search_target(
            TAB_WORKSPACE,
            Some("quake_visor"),
            false,
            SettingsLayoutMode::SubMenu,
        );
        assert_eq!(
            search_ui.active_sub_section_for_tab(TAB_WORKSPACE),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Quake
            ))
        );
        assert_eq!(
            search_ui.workspace_category.get(),
            WorkspaceSettingsCategory::Quake
        );

        // 6. Switching SubMenu -> Flat clears sub-section and restores All when no highlight active.
        search_ui.reconcile_for_layout_mode_change(TAB_WORKSPACE, SettingsLayoutMode::Flat);
        assert_eq!(search_ui.active_sub_section_for_tab(TAB_WORKSPACE), None);
        assert_eq!(
            search_ui.workspace_category.get(),
            WorkspaceSettingsCategory::All
        );

        // 7. Flat mode with a focused category chip preserves that topic when switching to SubMenu.
        search_ui
            .terminal_category
            .set(TerminalSettingsCategory::Input);
        search_ui.reconcile_for_layout_mode_change(TAB_TERMINAL, SettingsLayoutMode::SubMenu);
        assert_eq!(
            search_ui.active_sub_section_for_tab(TAB_TERMINAL),
            Some(SettingsSubSection::Terminal(
                TerminalSettingsCategory::Input
            ))
        );

        // 8. Active highlight is honored when switching Flat -> SubMenu.
        search_ui.highlighted_target = Some(SettingsHighlightTarget {
            tab_id: TAB_ABOUT.to_string(),
            anchor_id: "settings_management".to_string(),
            title: "Settings Backup".to_string(),
        });
        search_ui.reconcile_for_layout_mode_change(TAB_ABOUT, SettingsLayoutMode::SubMenu);
        assert_eq!(
            search_ui.active_sub_section_for_tab(TAB_ABOUT),
            Some(SettingsSubSection::About(AboutSettingsCategory::Backup))
        );

        // 9. Closing Preferences resets sub-section & categories cleanly.
        search_ui.reset_on_close();
        assert_eq!(search_ui.active_sub_section_for_tab(TAB_ABOUT), None);
        assert_eq!(
            search_ui.terminal_category.get(),
            TerminalSettingsCategory::All
        );
        assert_eq!(
            search_ui.workspace_category.get(),
            WorkspaceSettingsCategory::All
        );
        assert_eq!(search_ui.about_category.get(), AboutSettingsCategory::All);
    }

    #[test]
    fn sub_menu_rows_populate_localized_titles_descriptions_and_live_badges() {
        let term = TerminalSettings::default();
        let profiles = LocalProfileCatalog::default();
        let log_cfg = LogConfig::default();
        let ui = UiSettings::default();
        let ws = WorkspaceSettings::default();
        let mut win = WindowSettings::default();
        win.quake.enabled = true;
        let upd_snap = sample_update_snapshot();
        let upd_cfg = UpdateSettings::default();
        let ctx = SubMenuOverviewContext {
            terminal_settings: &term,
            local_profiles: &profiles,
            log_config: &log_cfg,
            ui_settings: &ui,
            workspace_settings: &ws,
            window_settings: &win,
            active_plugins: 12,
            total_plugins: 20,
            faulted_plugins: 0,
            installed_external_plugins: 0,
            update_snapshot: &upd_snap,
            update_settings: &upd_cfg,
        };

        for locale in [Locale::En, Locale::ZhCn] {
            let i18n = test_snapshot_for_locale(locale);

            let term_rows = build_sub_menu_rows(TAB_TERMINAL, &ctx, &i18n);
            assert_eq!(term_rows.len(), 5);
            for row in &term_rows {
                assert_ne!(row.sub_section.title(&i18n).trim(), "");
                assert_ne!(row.sub_section.description(&i18n).trim(), "");
                let badge = row
                    .badge_text
                    .as_deref()
                    .expect("Terminal sub-menu rows must display live badges");
                assert!(
                    !badge.contains("sections") && !badge.contains("项分组"),
                    "generic section count badge leaked: {badge}"
                );
            }

            let ws_rows = build_sub_menu_rows(TAB_WORKSPACE, &ctx, &i18n);
            assert_eq!(ws_rows.len(), 3);
            assert_eq!(ws_rows[2].badge_tone, Tone::Success); // Quake enabled
            assert!(
                ws_rows[2]
                    .badge_text
                    .as_deref()
                    .is_some_and(|b| b.contains('%')),
                "Quake badge should display edge + height percent"
            );

            let plugin_rows = build_sub_menu_rows(TAB_PLUGINS, &ctx, &i18n);
            assert_eq!(plugin_rows.len(), 2);
            assert_eq!(plugin_rows[0].badge_text.as_deref(), Some("12 / 20"));
            assert!(
                plugin_rows[1]
                    .badge_text
                    .as_deref()
                    .is_some_and(|b| b.contains('0')),
                "External plugins row must show '0 installed' instead of blank"
            );

            let about_rows = build_sub_menu_rows(TAB_ABOUT, &ctx, &i18n);
            assert_eq!(about_rows.len(), 2);
            assert!(
                about_rows[1]
                    .badge_text
                    .as_deref()
                    .is_some_and(|b| b.contains("v2")),
                "Backup & Reset row should show Schema v2 badge"
            );

            // Single-view tabs produce zero core sub-menu rows.
            assert_eq!(build_sub_menu_rows(TAB_KEYBINDINGS, &ctx, &i18n).len(), 0);
            assert_eq!(build_sub_menu_rows("themes", &ctx, &i18n).len(), 0);
        }
    }

    #[gpui_kit::test]
    fn settings_modal_renders_flat_submenu_overview_and_drilled_views_across_locales(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::core_settings::{
            CoreKeybindingsCallback, CoreKeybindingsUiState, CorePluginsUiState,
            CoreSettingsBundleCallback, CoreSettingsBundleUiState, CoreTerminalCallback,
            CoreTerminalUiState, CoreUpdateCallback, CoreWorkspaceUiState, SettingsModalMotion,
            render_core_settings_modal,
        };
        use gpui_kit::{AppContext as _, Context, Render, Window, px, size};
        use pawsh_config::{KeybindingsConfig, LogConfig, UiDensity, WorkspaceSettings};
        use pawsh_core::{SurfaceStyle, TabId, ThemePalette, ThemeTone, WindowId};
        use pawsh_motion::{PageTransitionController, PresencePhase};
        use pawsh_plugin_api::{CommandRegistry, ServiceRegistry};
        use pawsh_term::LocalProfileCatalog;
        use pawsh_ui::{UiExtensionRegistry, WorkspaceRenderView, host_action_sink};
        use std::path::Path;
        use std::sync::Arc;

        struct SubMenuModalHarness {
            active_tab: String,
            layout_mode: SettingsLayoutMode,
            ui_density: UiDensity,
            locale: Locale,
            search_ui: CoreSettingsSearchUiState,
            pages: PageTransitionController<String>,
        }

        impl Render for SubMenuModalHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                let i18n = test_snapshot_for_locale(self.locale);
                let theme = Arc::new(
                    ResolvedTheme::resolve(
                        &ThemePalette::core_default(),
                        &SurfaceStyle::core_opaque(),
                    )
                    .with_ui_preferences(1.0, self.ui_density.is_compact()),
                );
                let motion = MotionPolicy::instant();
                let term = TerminalSettings::default();
                let commands = CommandRegistry::new();
                let services = ServiceRegistry::new();
                let ui_ext = UiExtensionRegistry::new();
                let view = WorkspaceRenderView {
                    window_id: WindowId::new(),
                    theme: &theme,
                    motion: &motion,
                    i18n: &i18n,
                    system_tone: ThemeTone::Dark,
                    system_accent: None,
                    terminal_settings: &term,
                    active_sessions_display: pawsh_config::ActiveSessionsDisplay::TopTab,
                    chrome_layout: pawsh_ui::ChromeLayoutState::default(),
                    tabs: &[],
                    active_tab: TabId::new(),
                    active_pane: None,
                    active_session: None,
                    active_cursor: None,
                    active_env_style: None,
                    all_sessions: &[],
                    zoomed_pane: None,
                    font_zoom_percent: None,
                    window_focused: true,
                    viewport_size: window.viewport_size(),
                    active_overlay: None,
                    active_popover: None,
                    settings_open: true,
                    active_settings_tab: Some(self.active_tab.as_str()),
                    active_settings_sub_section: None,
                    settings_highlight_anchor: None,
                    mcp_server_enabled: false,
                    reduce_motion: true,
                    commands: &commands,
                    quick_connect: &[],
                    plugin_descriptors: &[],
                    services: &services,
                };
                let ui_cfg = UiSettings {
                    ui_density: self.ui_density,
                    settings_layout_mode: self.layout_mode,
                    ..UiSettings::default()
                };
                let modal_motion = SettingsModalMotion {
                    presence_phase: PresencePhase::Entered,
                    presence_progress: 1.0,
                    page_transition: &self.pages,
                };
                let sink = host_action_sink(|_, _, _| {});
                let search_cb: CoreSettingsSearchCallback = Rc::new(|_, _, _| {});
                let term_cb: CoreTerminalCallback = Rc::new(|_, _, _| {});
                let kb_cb: CoreKeybindingsCallback = Rc::new(|_, _, _| {});
                let plugins_cb: CorePluginsCallback = Rc::new(|_, _, _| {});
                let ws_cb: CoreWorkspaceCallback = Rc::new(|_, _, _| {});
                let upd_cb: CoreUpdateCallback = Rc::new(|_, _, _| {});
                let bundle_cb: CoreSettingsBundleCallback = Rc::new(|_, _, _| {});

                div()
                    .size_full()
                    .relative()
                    .child(render_core_settings_modal(
                        &self.active_tab,
                        &modal_motion,
                        &self.search_ui,
                        &CoreTerminalUiState::default(),
                        &CoreKeybindingsUiState::default(),
                        &CorePluginsUiState::default(),
                        &CoreWorkspaceUiState::default(),
                        &CoreSettingsBundleUiState::default(),
                        (1024, 720),
                        &KeybindingsConfig::default(),
                        &[],
                        &WorkspaceSettings::default(),
                        &WindowSettings::default(),
                        &ui_cfg,
                        &LogConfig::default(),
                        Path::new("."),
                        &LocalProfileCatalog::default(),
                        &sample_update_snapshot(),
                        &UpdateSettings::default(),
                        &view,
                        &ui_ext,
                        &sink,
                        &search_cb,
                        &term_cb,
                        &kb_cb,
                        &plugins_cb,
                        &ws_cb,
                        &upd_cb,
                        &bundle_cb,
                    ))
            }
        }

        cx.update(|cx| {
            cx.set_global(MotionPolicy::instant());
            cx.set_reduce_motion(true);
        });

        let win = cx.open_window(size(px(960.0), px(680.0)), |_, _| SubMenuModalHarness {
            active_tab: TAB_TERMINAL.to_string(),
            layout_mode: SettingsLayoutMode::Flat,
            ui_density: UiDensity::Comfortable,
            locale: Locale::En,
            search_ui: CoreSettingsSearchUiState::default(),
            pages: PageTransitionController::new(TAB_TERMINAL.to_string()),
        });
        cx.run_until_parked();

        let scenarios: [(
            &str,
            SettingsLayoutMode,
            Option<SettingsSubSection>,
            Locale,
            UiDensity,
        ); 10] = [
            (
                TAB_TERMINAL,
                SettingsLayoutMode::Flat,
                None,
                Locale::En,
                UiDensity::Comfortable,
            ),
            (
                TAB_TERMINAL,
                SettingsLayoutMode::SubMenu,
                None,
                Locale::En,
                UiDensity::Comfortable,
            ),
            (
                TAB_TERMINAL,
                SettingsLayoutMode::SubMenu,
                Some(SettingsSubSection::Terminal(
                    TerminalSettingsCategory::Display,
                )),
                Locale::ZhCn,
                UiDensity::Compact,
            ),
            (
                TAB_WORKSPACE,
                SettingsLayoutMode::SubMenu,
                None,
                Locale::ZhCn,
                UiDensity::Comfortable,
            ),
            (
                TAB_WORKSPACE,
                SettingsLayoutMode::SubMenu,
                Some(SettingsSubSection::Workspace(
                    WorkspaceSettingsCategory::Interface,
                )),
                Locale::En,
                UiDensity::Comfortable,
            ),
            (
                TAB_PLUGINS,
                SettingsLayoutMode::SubMenu,
                None,
                Locale::En,
                UiDensity::Comfortable,
            ),
            (
                TAB_PLUGINS,
                SettingsLayoutMode::SubMenu,
                Some(SettingsSubSection::Plugins(PluginsManagerTabMode::Builtin)),
                Locale::ZhCn,
                UiDensity::Compact,
            ),
            (
                TAB_PLUGINS,
                SettingsLayoutMode::SubMenu,
                Some(SettingsSubSection::Plugins(PluginsManagerTabMode::External)),
                Locale::En,
                UiDensity::Comfortable,
            ),
            (
                TAB_ABOUT,
                SettingsLayoutMode::SubMenu,
                Some(SettingsSubSection::About(AboutSettingsCategory::Backup)),
                Locale::ZhCn,
                UiDensity::Comfortable,
            ),
            (
                TAB_KEYBINDINGS,
                SettingsLayoutMode::SubMenu,
                None,
                Locale::En,
                UiDensity::Compact,
            ),
        ];

        for (tab, mode, sub, locale, density) in scenarios {
            win.update(cx, |h, _, cx| {
                h.active_tab = tab.to_string();
                h.pages.snap_to(tab.to_string());
                h.layout_mode = mode;
                h.locale = locale;
                h.ui_density = density;
                if let Some(s) = sub {
                    h.search_ui.enter_sub_section(s);
                } else {
                    h.search_ui.exit_sub_section();
                }
                cx.notify();
            })
            .unwrap();
            cx.run_until_parked();
            cx.update_window(win.into(), |_, window, cx| {
                window.draw(cx).clear(cx);
            })
            .unwrap();
        }
    }

    #[gpui_kit::test]
    fn hovered_sub_menu_rows_paint_exact_concentric_corners_without_bleed(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{
            AppContext as _, Context, Corners, Quad, Render, ScaledPixels, Window, point, px, size,
        };
        use pawsh_core::{SurfaceStyle, ThemePalette};
        use pawsh_ui::UiScale;
        use std::time::Duration;

        fn quad_corners(q: &Quad) -> (f32, f32, f32, f32) {
            let c: Corners<ScaledPixels> = q.corner_radii;
            (
                c.top_left.as_f32(),
                c.top_right.as_f32(),
                c.bottom_left.as_f32(),
                c.bottom_right.as_f32(),
            )
        }

        struct SubMenuCornerHarness {
            tab_id: &'static str,
            motion: MotionPolicy,
            ui_scale: f32,
            compact: bool,
            search_ui: CoreSettingsSearchUiState,
        }

        impl Render for SubMenuCornerHarness {
            fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
                window.set_rem_size(UiScale::new(self.ui_scale).rem_size());
                let i18n = test_snapshot_for_locale(Locale::En);
                let theme = ResolvedTheme::resolve(
                    &ThemePalette::core_default(),
                    &SurfaceStyle::core_opaque(),
                )
                .with_ui_preferences(self.ui_scale, self.compact);
                let term = TerminalSettings::default();
                let profiles = LocalProfileCatalog::default();
                let log_cfg = LogConfig::default();
                let ui = UiSettings::default();
                let ws = WorkspaceSettings::default();
                let win_cfg = WindowSettings::default();
                let upd_snap = sample_update_snapshot();
                let upd_cfg = UpdateSettings::default();
                let ctx = SubMenuOverviewContext {
                    terminal_settings: &term,
                    local_profiles: &profiles,
                    log_config: &log_cfg,
                    ui_settings: &ui,
                    workspace_settings: &ws,
                    window_settings: &win_cfg,
                    active_plugins: 4,
                    total_plugins: 8,
                    faulted_plugins: 0,
                    installed_external_plugins: 0,
                    update_snapshot: &upd_snap,
                    update_settings: &upd_cfg,
                };
                let nav = self.search_ui.nav_cells();
                let search_cb: CoreSettingsSearchCallback = Rc::new(|_, _, _| {});
                let plugins_cb: CorePluginsCallback = Rc::new(|_, _, _| {});
                let upd_cb: CoreUpdateCallback = Rc::new(|_, _, _| {});

                div()
                    .w(px(560.0))
                    .p(px(16.0))
                    .bg(theme.components.bg)
                    .child(render_sub_menu_overview(
                        self.tab_id,
                        &ctx,
                        &nav,
                        false,
                        false,
                        &i18n,
                        &theme,
                        self.motion,
                        &search_cb,
                        &plugins_cb,
                        &upd_cb,
                        None,
                        None,
                        None,
                        None,
                    ))
            }
        }

        let cases = [
            (MotionPolicy::ultra(), 1.0_f32, false),
            (MotionPolicy::low_end(), 1.0_f32, true),
            (MotionPolicy::low_end(), 1.25_f32, false),
        ];

        for (policy, ui_scale, compact) in cases {
            cx.update(|cx| {
                cx.set_global(policy);
                cx.set_reduce_motion(!policy.enabled);
            });

            let win = cx.open_window(size(px(720.0), px(1200.0)), |_, _| SubMenuCornerHarness {
                tab_id: TAB_TERMINAL,
                motion: policy,
                ui_scale,
                compact,
                search_ui: CoreSettingsSearchUiState::default(),
            });
            cx.run_until_parked();

            let (base_quads, scale_factor, rem_size) = cx
                .update_window(win.into(), |_, window, cx| {
                    window.draw(cx).clear(cx);
                    (
                        window.painted_quads(),
                        window.scale_factor(),
                        window.rem_size(),
                    )
                })
                .expect("initial draw");

            let probe_theme =
                ResolvedTheme::resolve(&ThemePalette::core_default(), &SurfaceStyle::core_opaque())
                    .with_ui_preferences(ui_scale, compact);
            let radius_md = probe_theme.components.radius_md;
            let expected_inner =
                f32::from(GroupRowPosition::inner_radius(radius_md, rem_size, 1.0)) * scale_factor;
            // Find the SettingsGroup outer container quad (width ~528px, 1px border, radius_md * scale).
            let expected_outer_r = (radius_md * ui_scale) * scale_factor;
            let group_quad = base_quads
                .iter()
                .filter(|q| {
                    q.border_widths.top.as_f32() >= 0.5 * scale_factor
                        && (q.corner_radii.top_left.as_f32() - expected_outer_r).abs() <= 0.5
                        && q.bounds.size.width.as_f32() >= 480.0 * scale_factor
                        && q.bounds.size.height.as_f32() >= 180.0 * scale_factor
                })
                .max_by(|a, b| {
                    a.bounds
                        .size
                        .height
                        .as_f32()
                        .total_cmp(&b.bounds.size.height.as_f32())
                })
                .copied()
                .expect("SettingsGroup outer bordered quad must be painted");

            let group_x = group_quad.bounds.origin.x.as_f32() / scale_factor;
            let group_y = group_quad.bounds.origin.y.as_f32() / scale_factor;
            let group_w = group_quad.bounds.size.width.as_f32() / scale_factor;
            let group_h = group_quad.bounds.size.height.as_f32() / scale_factor;

            for (label, target_y, expected_pos) in [
                ("first", group_y + 20.0 * ui_scale, GroupRowPosition::First),
                ("middle", group_y + group_h * 0.5, GroupRowPosition::Middle),
                (
                    "last",
                    group_y + group_h - 20.0 * ui_scale,
                    GroupRowPosition::Last,
                ),
            ] {
                let target_pt = point(px(group_x + group_w * 0.5), px(target_y));
                cx.update_window(win.into(), |_, window, cx| {
                    window.simulate_mouse_move(target_pt, cx);
                })
                .expect("simulate hover");
                cx.run_until_parked();

                if policy.enabled && policy.control_transitions {
                    for _ in 0..4 {
                        cx.executor().advance_clock(Duration::from_millis(80));
                        cx.update_window(win.into(), |_, window, cx| {
                            let _ = window.simulate_next_frame(cx);
                        })
                        .expect("advance hover animation");
                        cx.run_until_parked();
                    }
                }

                let hovered_quads = cx
                    .update_window(win.into(), |_, window, cx| {
                        window.draw(cx).clear(cx);
                        window.painted_quads()
                    })
                    .expect("collect hovered quads");

                // Match the full-width borderless hover-fill quad inside the SettingsGroup at target_pt.
                let pt_y_scaled = f32::from(target_pt.y) * scale_factor;
                let fill_quad = hovered_quads
                    .iter()
                    .rev()
                    .find(|q| {
                        q.border_widths.top.as_f32() <= 0.01
                            && q.background.as_solid().is_some_and(|c| c.a > 0.01)
                            && q.bounds.size.width.as_f32() >= (group_w - 6.0) * scale_factor
                            && q.bounds.size.height.as_f32() < (group_h * 0.5) * scale_factor
                            && q.bounds.origin.y.as_f32() <= pt_y_scaled
                            && (q.bounds.origin.y.as_f32() + q.bounds.size.height.as_f32())
                                >= pt_y_scaled
                    })
                    .copied()
                    .unwrap_or_else(|| {
                        panic!(
                            "hovered fill quad missing for Terminal {label} row (policy={policy:?}, scale={ui_scale}, compact={compact})"
                        )
                    });

                let (tl, tr, bl, br) = quad_corners(&fill_quad);
                let (exp_tl, exp_tr, exp_bl, exp_br) = match expected_pos {
                    GroupRowPosition::Only => (
                        expected_inner,
                        expected_inner,
                        expected_inner,
                        expected_inner,
                    ),
                    GroupRowPosition::First => (expected_inner, expected_inner, 0.0, 0.0),
                    GroupRowPosition::Middle => (0.0, 0.0, 0.0, 0.0),
                    GroupRowPosition::Last => (0.0, 0.0, expected_inner, expected_inner),
                };
                assert!(
                    (tl - exp_tl).abs() <= 0.2
                        && (tr - exp_tr).abs() <= 0.2
                        && (bl - exp_bl).abs() <= 0.2
                        && (br - exp_br).abs() <= 0.2,
                    "Terminal sub-menu {label} row ({expected_pos:?}, scale={ui_scale}, compact={compact}) hover corners mismatch: expected ({exp_tl:.2}, {exp_tr:.2}, {exp_bl:.2}, {exp_br:.2}), got ({tl:.2}, {tr:.2}, {bl:.2}, {br:.2})"
                );
            }
        }
    }
}
