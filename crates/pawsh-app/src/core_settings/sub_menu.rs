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
    CoreSettingsSearchCallback, CoreWorkspaceAction, CoreWorkspaceCallback, PluginBrowserAction,
    PluginsManagerTabMode, TAB_ABOUT, TAB_PLUGINS, TAB_TERMINAL, TAB_UPDATES, TAB_WORKSPACE,
    TerminalSettingsCategory, WorkspaceSettingsCategory, resolve_about_nav_badge,
    search::SettingsNavCells,
};
use crate::i18n::{AppSettingsKey, ExternalPluginKey};
use crate::updater::{UpdateSnapshot, UpdateStatus};
use gpui_kit::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, ComponentTheme, ControlSize, Icon, SegmentedControl,
    SegmentedItem, SegmentedPillStyle, SettingsGroup, Tone,
};
use pawsh_config::{
    SettingsLayoutMode, TerminalSettings, UiSettings, UpdateSettings, WindowSettings,
};
use pawsh_core::I18nSnapshot;
use pawsh_motion::{MotionPolicy, lerp_hsla, with_hover_motion};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{I18nUiExt, WhenExt, ui_rem};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Focused sub-section drilled into while Preferences uses [`SettingsLayoutMode::SubMenu`].
///
/// Invariant: `Terminal`, `Workspace`, and `About` variants never wrap their `::All` catch-all
/// variant; use the smart constructors ([`Self::terminal`], [`Self::workspace`], [`Self::about`])
/// to build them safely.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsSubSection {
    Terminal(TerminalSettingsCategory),
    Workspace(WorkspaceSettingsCategory),
    Plugins(PluginsManagerTabMode),
    About(AboutSettingsCategory),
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

    /// Constructs an `About` sub-section, returning `None` for [`AboutSettingsCategory::All`].
    #[inline]
    #[must_use]
    pub const fn about(cat: AboutSettingsCategory) -> Option<Self> {
        match cat {
            AboutSettingsCategory::All => None,
            other => Some(Self::About(other)),
        }
    }

    /// Canonical parent tab slug that owns this sub-section.
    #[inline]
    #[must_use]
    pub const fn tab_id(self) -> &'static str {
        match self {
            Self::Terminal(_) => TAB_TERMINAL,
            Self::Workspace(_) => TAB_WORKSPACE,
            Self::Plugins(_) => TAB_PLUGINS,
            Self::About(_) => TAB_ABOUT,
        }
    }

    /// Returns `true` when this sub-section belongs to `tab_id` (handling `updates` -> `about`).
    #[inline]
    #[must_use]
    pub fn matches_tab(self, tab_id: &str) -> bool {
        let normalized = if tab_id == TAB_UPDATES {
            TAB_ABOUT
        } else {
            tab_id
        };
        self.tab_id() == normalized
    }

    /// Stable slug used in element IDs and tests.
    #[inline]
    #[must_use]
    pub const fn slug(self) -> &'static str {
        match self {
            Self::Terminal(cat) => cat.slug(),
            Self::Workspace(cat) => cat.slug(),
            Self::Plugins(PluginsManagerTabMode::Builtin) => "builtin",
            Self::Plugins(PluginsManagerTabMode::External) => "external",
            Self::About(cat) => cat.slug(),
        }
    }

    /// Leading icon representing this sub-section.
    #[inline]
    #[must_use]
    pub const fn icon(self) -> IconName {
        match self {
            Self::Terminal(cat) => cat.icon(),
            Self::Workspace(cat) => cat.icon(),
            Self::Plugins(PluginsManagerTabMode::Builtin) => IconName::Puzzle,
            Self::Plugins(PluginsManagerTabMode::External) => IconName::Package,
            Self::About(cat) => cat.icon(),
        }
    }

    /// Localized title displayed on the sub-menu row and drilled-in page header.
    #[must_use]
    pub fn title(self, i18n: &I18nSnapshot) -> SharedString {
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
        }
    }

    /// Localized description displayed below the title in the sub-menu row and drilled-in header.
    #[must_use]
    pub fn description(self, i18n: &I18nSnapshot) -> SharedString {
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
            Self::Workspace(WorkspaceSettingsCategory::Quake) => AppSettingsKey::WsCatQuakeDesc,
            Self::Workspace(
                WorkspaceSettingsCategory::Integrations | WorkspaceSettingsCategory::All,
            ) => AppSettingsKey::WsCatIntegrationsDesc,
            Self::Plugins(PluginsManagerTabMode::Builtin) => AppSettingsKey::PluginsSubBuiltinDesc,
            Self::Plugins(PluginsManagerTabMode::External) => {
                AppSettingsKey::PluginsSubExternalDesc
            }
            Self::About(AboutSettingsCategory::Updates) => AppSettingsKey::AboutCatUpdatesDesc,
            Self::About(AboutSettingsCategory::Backup) => AppSettingsKey::AboutCatBackupDesc,
            Self::About(AboutSettingsCategory::Info | AboutSettingsCategory::All) => {
                AppSettingsKey::AboutCatInfoDesc
            }
        };
        i18n.msg_shared(key)
    }

    /// Returns `true` when `anchor_id` renders inside this sub-section.
    #[inline]
    #[must_use]
    pub fn includes_anchor(self, anchor_id: &str) -> bool {
        match self {
            Self::Terminal(cat) => cat.includes_anchor(anchor_id),
            Self::Workspace(cat) => cat.includes_anchor(anchor_id),
            Self::About(cat) => cat.includes_anchor(anchor_id),
            Self::Plugins(_) => true,
        }
    }

    /// Maps a Settings Search jump target `(tab_id, anchor_id, has_sub_query)` to the exact
    /// sub-section to drill into when Preferences is in [`SettingsLayoutMode::SubMenu`].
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
            TAB_ABOUT | TAB_UPDATES => {
                anchor_id.and_then(|a| Self::about(AboutSettingsCategory::for_anchor(a)))
            }
            TAB_PLUGINS => has_sub_query.then_some(Self::Plugins(PluginsManagerTabMode::Builtin)),
            _ => None,
        }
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

/// Live context snapshot used to populate at-a-glance badges on sub-menu rows.
pub struct SubMenuOverviewContext<'a> {
    pub terminal_settings: &'a TerminalSettings,
    pub ui_settings: &'a UiSettings,
    pub window_settings: &'a WindowSettings,
    pub mcp_server_enabled: bool,
    pub active_plugins: usize,
    pub total_plugins: usize,
    pub installed_external_plugins: usize,
    pub update_snapshot: &'a UpdateSnapshot,
    pub update_settings: &'a UpdateSettings,
}

/// Builds the ordered list of sub-menu rows for `tab_id` (empty for single-view tabs).
#[must_use]
pub fn build_sub_menu_rows(
    tab_id: &str,
    ctx: &SubMenuOverviewContext<'_>,
    i18n: &I18nSnapshot,
) -> Vec<SubMenuRowSpec> {
    let sections_badge = |count: usize| -> Option<SharedString> {
        Some(i18n.fmt_shared(AppSettingsKey::prefs_submenu_sections_count(count)))
    };

    match tab_id {
        TAB_TERMINAL => {
            let input_sections = if cfg!(target_os = "macos") { 4 } else { 3 };
            let font_size_badge =
                SharedString::from(format!("{:.0}px", ctx.terminal_settings.font_size.round()));
            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::General),
                    badge_text: sections_badge(4),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::Display),
                    badge_text: Some(font_size_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::Input),
                    badge_text: sections_badge(input_sections),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::History),
                    badge_text: sections_badge(3),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Terminal(TerminalSettingsCategory::System),
                    badge_text: sections_badge(3),
                    badge_tone: Tone::Neutral,
                },
            ]
        }
        TAB_WORKSPACE => {
            let scale_badge =
                SharedString::from(format!("{}%", ctx.ui_settings.ui_scale_percent()));
            let (quake_badge, quake_tone) = if ctx.window_settings.quake.enabled {
                (
                    Some(i18n.msg_shared(AppSettingsKey::PrefsSubMenuStatusOn)),
                    Tone::Success,
                )
            } else {
                (
                    Some(i18n.msg_shared(AppSettingsKey::PrefsSubMenuStatusOff)),
                    Tone::Neutral,
                )
            };
            let (mcp_badge, mcp_tone) = if ctx.mcp_server_enabled {
                (
                    Some(i18n.msg_shared(AppSettingsKey::PrefsSubMenuStatusOn)),
                    Tone::Success,
                )
            } else {
                (
                    Some(i18n.msg_shared(AppSettingsKey::PrefsSubMenuStatusOff)),
                    Tone::Neutral,
                )
            };
            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(
                        WorkspaceSettingsCategory::Interface,
                    ),
                    badge_text: Some(scale_badge),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(WorkspaceSettingsCategory::Window),
                    badge_text: sections_badge(3),
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(WorkspaceSettingsCategory::Quake),
                    badge_text: quake_badge,
                    badge_tone: quake_tone,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Workspace(
                        WorkspaceSettingsCategory::Integrations,
                    ),
                    badge_text: mcp_badge,
                    badge_tone: mcp_tone,
                },
            ]
        }
        TAB_PLUGINS => {
            let builtin_badge = (ctx.total_plugins > 0).then(|| {
                i18n.fmt_shared(AppSettingsKey::plugins_group_count(
                    ctx.active_plugins,
                    ctx.total_plugins,
                ))
            });
            let external_badge = (ctx.installed_external_plugins > 0).then(|| {
                i18n.fmt_shared(AppSettingsKey::prefs_submenu_installed_count(
                    ctx.installed_external_plugins,
                ))
            });
            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Plugins(PluginsManagerTabMode::Builtin),
                    badge_text: builtin_badge,
                    badge_tone: if ctx.active_plugins > 0 {
                        Tone::Accent
                    } else {
                        Tone::Neutral
                    },
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::Plugins(PluginsManagerTabMode::External),
                    badge_text: external_badge,
                    badge_tone: Tone::Accent,
                },
            ]
        }
        TAB_ABOUT | TAB_UPDATES => {
            let update_badge = resolve_about_nav_badge(ctx.update_snapshot, ctx.update_settings);
            let (updates_text, updates_tone) = if let Some(avail) = update_badge {
                let tone = if matches!(ctx.update_snapshot.status, UpdateStatus::ReadyToInstall(_))
                {
                    Tone::Success
                } else {
                    Tone::Accent
                };
                (Some(SharedString::from(avail)), tone)
            } else {
                (
                    Some(SharedString::from(format!(
                        "v{}",
                        ctx.update_snapshot.current_version
                    ))),
                    Tone::Neutral,
                )
            };
            let target_badge = SharedString::from(format!(
                "{} · {}",
                ctx.update_snapshot.platform.os, ctx.update_snapshot.platform.arch
            ));
            vec![
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::About(AboutSettingsCategory::Updates),
                    badge_text: updates_text,
                    badge_tone: updates_tone,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::About(AboutSettingsCategory::Backup),
                    badge_text: None,
                    badge_tone: Tone::Neutral,
                },
                SubMenuRowSpec {
                    sub_section: SettingsSubSection::About(AboutSettingsCategory::Info),
                    badge_text: Some(target_badge),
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

/// Renders the macOS System Settings-style secondary sub-menu overview list for `tab_id`.
#[allow(
    clippy::too_many_arguments,
    reason = "sub-menu renderer threads overview context, navigation cells, theme, motion, and callbacks"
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
) -> AnyElement {
    let comp = &theme.components;
    let rows = build_sub_menu_rows(tab_id, ctx, i18n);
    let m = comp.metrics;
    let icon_box_sz = if m.row_pad_y <= 5.0 { 26.0 } else { 30.0 };
    let row_py = if m.row_pad_y <= 5.0 { 8.0 } else { 11.0 };
    let row_px = m.row_pad_x + 2.0;

    let mut group = SettingsGroup::new(comp).motion(motion);
    for spec in rows {
        let sub = spec.sub_section;
        let title = sub.title(i18n);
        let desc = sub.description(i18n);
        let id_hash = sub_menu_row_hash(tab_id, sub.slug());
        let hover_bg = theme.control_hover_bg;
        let base_bg = theme.control_bg.alpha(0.0);
        let icon_bg = theme.accent_subtle_bg;
        let icon_border = theme.accent.alpha(if comp.is_light { 0.22 } else { 0.28 });
        let icon_fg = theme.accent;
        let text_fg = theme.text;
        let muted_fg = theme.text_muted;
        let chevron_base = theme.text_muted.alpha(0.55);
        let chevron_hover = theme.accent;
        let radius_sm = comp.radius_sm;
        let badge_el = spec.badge_text.map(|text| {
            Badge::new(text, comp)
                .tone(spec.badge_tone)
                .size(ControlSize::Xs)
        });
        let a11y_label = SharedString::from(format!("{} — {}", title.as_ref(), desc.as_ref()));

        let nav_click = nav_cells.clone();
        let search_cb = Rc::clone(on_search_action);
        let plugins_cb = Rc::clone(on_plugins_action);

        let row = with_hover_motion(
            ElementId::from(("settings-submenu-row-hover", id_hash)),
            !disabled,
            &motion,
            move |hover_t| {
                let mut el = div()
                    .id(ElementId::from(("settings-submenu-row", id_hash)))
                    .role(gpui_kit::Role::Button)
                    .aria_label(a11y_label)
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .px(ui_rem(row_px))
                    .py(ui_rem(row_py))
                    .bg(lerp_hsla(
                        base_bg,
                        hover_bg,
                        if disabled { 0.0 } else { hover_t },
                    ))
                    .when(!disabled, |d| {
                        d.cursor_pointer().on_click(move |_, window, cx| {
                            nav_click.enter_sub_section(sub);
                            if let SettingsSubSection::Plugins(mode) = sub {
                                plugins_cb(
                                    CorePluginsAction::Browser(PluginBrowserAction::SetMode(mode)),
                                    window,
                                    cx,
                                );
                            }
                            if has_highlight {
                                search_cb(CoreSettingsSearchAction::ClearHighlight, window, cx);
                            }
                            window.refresh();
                        })
                    })
                    .flex()
                    .items_center()
                    .gap(ui_rem(12.0))
                    .child(
                        div()
                            .w(ui_rem(icon_box_sz))
                            .h(ui_rem(icon_box_sz))
                            .flex_shrink_0()
                            .rounded(ui_rem(radius_sm + 1.0))
                            .bg(icon_bg)
                            .border_1()
                            .border_color(icon_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(sub.icon(), ICON_INLINE, icon_fg)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(text_fg)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(title),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(11.0))
                                    .text_color(muted_fg)
                                    .child(desc),
                            ),
                    );

                if let Some(badge) = badge_el {
                    el = el.child(div().flex_shrink_0().child(badge));
                }

                el.child(div().flex_shrink_0().child(Icon::new(
                    IconName::ChevronRight,
                    ICON_SM,
                    lerp_hsla(chevron_base, chevron_hover, hover_t),
                )))
            },
        );
        group = group.child(row);
    }

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(10.0))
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
    reason = "drilled-in header bar threads labels, nav cells, highlight flag, theme, motion, and callback"
)]
pub(crate) fn render_sub_menu_back_bar(
    group_label: SharedString,
    parent_title: SharedString,
    sub_title: SharedString,
    nav_cells: &SettingsNavCells,
    has_highlight: bool,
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
            if has_highlight {
                search_cb_btn(CoreSettingsSearchAction::ClearHighlight, window, cx);
            }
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
                        if has_highlight {
                            search_cb_crumb(CoreSettingsSearchAction::ClearHighlight, window, cx);
                        }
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

        let term_display = SettingsSubSection::terminal(TerminalSettingsCategory::Display).unwrap();
        assert_eq!(term_display.tab_id(), TAB_TERMINAL);
        assert!(term_display.matches_tab(TAB_TERMINAL));
        assert!(!term_display.matches_tab(TAB_WORKSPACE));

        let about_backup = SettingsSubSection::about(AboutSettingsCategory::Backup).unwrap();
        assert_eq!(about_backup.tab_id(), TAB_ABOUT);
        assert!(about_backup.matches_tab(TAB_ABOUT));
        assert!(about_backup.matches_tab(TAB_UPDATES));
    }

    #[test]
    fn search_target_routes_to_exact_sub_section_across_all_categories() {
        // Terminal anchors
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_TERMINAL, Some("language"), false),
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

        // Workspace anchors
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
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("quake_layout"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Quake
            ))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_WORKSPACE, Some("mcp_server"), false),
            Some(SettingsSubSection::Workspace(
                WorkspaceSettingsCategory::Integrations
            ))
        );

        // About & Updates alias anchors
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_ABOUT, Some("settings_management"), false),
            Some(SettingsSubSection::About(AboutSettingsCategory::Backup))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_UPDATES, Some("release_notes"), false),
            Some(SettingsSubSection::About(AboutSettingsCategory::Updates))
        );
        assert_eq!(
            SettingsSubSection::for_search_target(TAB_ABOUT, Some("build_info"), false),
            Some(SettingsSubSection::About(AboutSettingsCategory::Info))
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
        search_ui.enter_sub_section(sub_display);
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
        let ui = UiSettings::default();
        let mut win = WindowSettings::default();
        win.quake.enabled = true;
        let upd_snap = sample_update_snapshot();
        let upd_cfg = UpdateSettings::default();
        let ctx = SubMenuOverviewContext {
            terminal_settings: &term,
            ui_settings: &ui,
            window_settings: &win,
            mcp_server_enabled: true,
            active_plugins: 12,
            total_plugins: 20,
            installed_external_plugins: 2,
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
            }

            let ws_rows = build_sub_menu_rows(TAB_WORKSPACE, &ctx, &i18n);
            assert_eq!(ws_rows.len(), 4);
            assert_eq!(ws_rows[2].badge_tone, Tone::Success); // Quake enabled
            assert_eq!(ws_rows[3].badge_tone, Tone::Success); // MCP enabled

            let plugin_rows = build_sub_menu_rows(TAB_PLUGINS, &ctx, &i18n);
            assert_eq!(plugin_rows.len(), 2);
            assert_eq!(plugin_rows[0].badge_text.as_deref(), Some("12 / 20"));
            assert!(plugin_rows[1].badge_text.is_some());

            let about_rows = build_sub_menu_rows(TAB_ABOUT, &ctx, &i18n);
            assert_eq!(about_rows.len(), 3);
            assert_eq!(about_rows[0].badge_text.as_deref(), Some("v1.9.0"));

            // Single-view tabs produce zero sub-menu rows.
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
}
