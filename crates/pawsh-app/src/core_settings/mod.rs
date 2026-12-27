//! Core floating responsive Preferences modal with a grouped scrollable Left Navigation
//! Rail (`General`, `Appearance`, `Terminal & Tools`, `Remote & Security`, `Extensions` +
//! pinned `Plugins` footer) and a wide scrollable right content pane.
//!
//! Designed to scale cleanly to 13–30+ plugin settings tabs in both English and `zh-CN`
//! with zero text overlap, zero horizontal clipping, and zero PTY resize storms.

use pawsh_ui::ui_rem;
pub mod about_tab;
pub mod history_section;
pub mod keybindings_tab;
pub mod panel_positions_section;
pub mod plugins_tab;
pub mod profile_editor;
pub mod search;
pub mod settings_bundle_ui;
mod shell_integration_section;
pub mod terminal_emulation_section;
pub mod terminal_tab;
pub mod workspace_tab;

use crate::i18n::AppSettingsKey;
use crate::updater::{UpdateSnapshot, UpdateStatus};
pub use about_tab::{CoreUpdateAction, CoreUpdateCallback};
use gpui_kit::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, canvas, div, point, px,
};
pub use keybindings_tab::{
    CoreKeybindingsAction, CoreKeybindingsCallback, CoreKeybindingsUiState, KeybindingsFilterMode,
    TAB_KEYBINDINGS,
};
use pawsh_components::{
    ButtonVariant, ControlSize, Icon, IconButton, IconSource, NavGroupHeader, NavRailItem,
    SearchInput,
};
use pawsh_config::{
    KeybindingConflict, KeybindingsConfig, LogConfig, UiSettings, UpdateSettings, WindowSettings,
    WorkspaceSettings,
};
use pawsh_core::CoreKey;
use pawsh_motion::{
    MotionTokens, PageTransitionController, PrepaintMotionElement, PresencePhase, SmoothScrollExt,
};
use pawsh_plugin_api::{HostAction, PluginState, SettingsTabDescriptor};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::icons::{ICON_TOOLBAR, IconName};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, I18nUiExt, UiExtensionRegistry,
    ViewportScaleMetrics, WhenExt, WorkspaceRenderView,
};
pub use plugins_tab::{CorePluginsAction, CorePluginsCallback, CorePluginsUiState};
pub use profile_editor::{
    CoreProfileEditorAction, CoreProfileEditorCallback, CoreProfileEditorState,
    LocalProfileEditorModalProps, ProfileEditorKeyOutcome, render_local_profile_editor_modal,
};
use rustc_hash::FxHasher;
pub use search::{
    CoreSettingsSearchAction, CoreSettingsSearchCallback, CoreSettingsSearchUiState,
    SettingsHighlightTarget, SettingsSearchJumpTarget, SettingsSearchKind, SettingsSearchScope,
};
pub use settings_bundle_ui::{
    CoreSettingsBundleAction, CoreSettingsBundleCallback, CoreSettingsBundleUiState,
    SettingsBundleStatusBanner, SettingsImportPreviewModalProps, SettingsResetConfirmModalProps,
    render_settings_bundle_section, render_settings_import_preview_modal,
    render_settings_reset_confirm_modal,
};
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
pub use terminal_tab::{
    CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState, TerminalAdvancedAction,
    TerminalAdvancedActionHandler, apply_terminal_advanced_action,
};
pub use workspace_tab::{
    CoreWorkspaceAction, CoreWorkspaceCallback, CoreWorkspaceUiState, TAB_WORKSPACE,
};

/// Default logical width of Core's floating Preferences modal (for callers referencing it).
pub const SETTINGS_PANEL_WIDTH: f32 = 800.0;
const SETTINGS_MODAL_MIN_WIDTH: f32 = 640.0;
const SETTINGS_MODAL_MAX_WIDTH: f32 = 820.0;
const SETTINGS_MODAL_DEFAULT_HEIGHT: f32 = 620.0;
const SETTINGS_MODAL_MIN_HEIGHT: f32 = 400.0;
const SETTINGS_MODAL_MAX_HEIGHT: f32 = 680.0;
const SETTINGS_NAV_WIDTH: f32 = 204.0;
const SETTINGS_NAV_COMPACT_WIDTH: f32 = 184.0;
const SETTINGS_NAV_NARROW_WIDTH: f32 = 152.0;
const SETTINGS_CONTENT_MAX_WIDTH: f32 = 580.0;
const SETTINGS_TAB_SLIDE_Y: f32 = 16.0;

/// Stable zero-allocation hash for settings tab slugs used in GPUI tuple `ElementId`s.
#[inline]
fn settings_tab_id_hash(tab_id: &str) -> u64 {
    let mut hasher = FxHasher::default();
    tab_id.hash(&mut hasher);
    hasher.finish()
}

/// Stateful motion snapshot passed into [`render_core_settings_modal`] so the modal smoothly
/// animates both entrance and click-through exit, plus vertical directional tab transitions.
pub struct SettingsModalMotion<'a> {
    pub presence_phase: PresencePhase,
    pub presence_progress: f32,
    pub page_transition: &'a PageTransitionController<String>,
}

/// Canonical slug for Core's built-in `Terminal` preferences tab.
pub const TAB_TERMINAL: &str = "terminal";
/// Canonical slug for Core's built-in `About` tab (includes version & auto-updater).
pub const TAB_ABOUT: &str = "about";
/// Compatibility alias resolving to [`TAB_ABOUT`].
pub const TAB_UPDATES: &str = "updates";
/// Canonical slug for Core's built-in `Plugins` manager tab.
pub const TAB_PLUGINS: &str = "plugins";

/// Logical section group in the Preferences left navigation rail.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsNavGroup {
    Appearance,
    Tools,
    Remote,
    Extensions,
}

impl SettingsNavGroup {
    const fn i18n_key(self) -> AppSettingsKey {
        match self {
            Self::Appearance => AppSettingsKey::PrefsGroupAppearance,
            Self::Tools => AppSettingsKey::PrefsGroupTools,
            Self::Remote => AppSettingsKey::PrefsGroupRemote,
            Self::Extensions => AppSettingsKey::PrefsGroupExtensions,
        }
    }
}

/// Classifies a plugin-contributed [`SettingsTabDescriptor`] into a clean left-rail group.
#[must_use]
pub fn classify_settings_tab_group(tab: &SettingsTabDescriptor) -> SettingsNavGroup {
    match tab.id.as_str() {
        "themes" | "colors" | "acrylic" | "motion" | "minimap" => SettingsNavGroup::Appearance,
        "highlighter" | "intellisense" | "command_blocks" | "telemetry" | "tabs" | "search"
        | "notifications" | "quick_launch" | "history_panel" | "cloud_sync" | "shortcuts_hud"
        | "triggers" | "recorder" | "ai" => SettingsNavGroup::Tools,
        "ssh" | "env_isolation" | "ssh_tunnels" | "scp" | "sftp" | "serial" | "telnet"
        | "containers" | "mosh" | "mux" | "vnc" | "rdp" => SettingsNavGroup::Remote,
        _ => {
            if tab.priority < 40 {
                SettingsNavGroup::Appearance
            } else {
                SettingsNavGroup::Extensions
            }
        }
    }
}

/// Returns all visible Preferences tab slugs in exact top-to-bottom left-rail display order
/// so vertical [`PageTransitionController`] slides travel in the natural rail direction.
#[must_use]
pub fn ordered_settings_tabs(ui_extensions: &UiExtensionRegistry) -> Vec<&str> {
    let mut appearance = Vec::new();
    let mut tools = Vec::new();
    let mut remote = Vec::new();
    let mut extensions = Vec::new();
    for ptab in ui_extensions.settings_tabs() {
        match classify_settings_tab_group(ptab) {
            SettingsNavGroup::Appearance => appearance.push(ptab.id.as_str()),
            SettingsNavGroup::Tools => tools.push(ptab.id.as_str()),
            SettingsNavGroup::Remote => remote.push(ptab.id.as_str()),
            SettingsNavGroup::Extensions => extensions.push(ptab.id.as_str()),
        }
    }
    let mut out =
        Vec::with_capacity(5 + appearance.len() + tools.len() + remote.len() + extensions.len());
    out.push(TAB_TERMINAL);
    out.push(TAB_KEYBINDINGS);
    out.push(TAB_WORKSPACE);
    out.extend(appearance);
    out.extend(tools);
    out.extend(remote);
    out.extend(extensions);
    out.push(TAB_PLUGINS);
    out.push(TAB_ABOUT);
    out
}

/// Computes responsive `(modal_width, modal_height, nav_rail_width)` in logical viewport pixels
/// from [`ViewportScaleMetrics`] while clamping cleanly inside the window viewport.
#[must_use]
pub fn compute_settings_modal_geometry(metrics: ViewportScaleMetrics) -> (f32, f32, f32) {
    let scale = metrics.scale;
    let modal_w = if metrics.has_valid_width() {
        let vw = metrics.viewport_width_px();
        let max_fit = (vw - 24.0).max(320.0);
        (vw - 64.0)
            .clamp(
                scale.to_px_f32(SETTINGS_MODAL_MIN_WIDTH),
                scale.to_px_f32(SETTINGS_MODAL_MAX_WIDTH),
            )
            .min(max_fit)
    } else {
        scale.to_px_f32(SETTINGS_PANEL_WIDTH)
    };
    let modal_h = if metrics.has_valid_height() {
        let vh = metrics.viewport_height_px();
        let max_fit = (vh - 24.0).max(280.0);
        (vh - 72.0)
            .clamp(
                scale.to_px_f32(SETTINGS_MODAL_MIN_HEIGHT),
                scale.to_px_f32(SETTINGS_MODAL_MAX_HEIGHT),
            )
            .min(max_fit)
    } else {
        scale.to_px_f32(SETTINGS_MODAL_DEFAULT_HEIGHT)
    };
    let modal_design_w = scale.to_design(modal_w);
    let nav_design_w = if modal_design_w < 640.0 {
        SETTINGS_NAV_NARROW_WIDTH
    } else if modal_design_w < 700.0 {
        SETTINGS_NAV_COMPACT_WIDTH
    } else {
        SETTINGS_NAV_WIDTH
    };
    let nav_w = scale
        .to_px_f32(nav_design_w)
        .min((modal_w * 0.34).max(120.0));
    (modal_w, modal_h, nav_w)
}

/// Resolves the effective active tab slug, falling back cleanly to `TAB_TERMINAL`
/// if a previously selected plugin tab was just deactivated.
pub fn resolve_active_settings_tab<'a>(
    requested: &'a str,
    ui_extensions: &UiExtensionRegistry,
) -> &'a str {
    if requested == TAB_TERMINAL
        || requested == TAB_KEYBINDINGS
        || requested == TAB_WORKSPACE
        || requested == TAB_PLUGINS
        || requested == TAB_ABOUT
    {
        return requested;
    }
    if requested == TAB_UPDATES {
        return TAB_ABOUT;
    }
    if ui_extensions
        .settings_tabs()
        .iter()
        .any(|t| t.id == requested)
    {
        return requested;
    }
    TAB_TERMINAL
}

/// Renders Core's floating centered Preferences modal with a grouped scrollable left
/// navigation rail, vertical directional tab transitions, and presence-driven enter/exit motion.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI preferences modal threads independent tab states, configs, and callbacks"
)]
pub fn render_core_settings_modal(
    active_tab: &str,
    modal_motion: &SettingsModalMotion<'_>,
    settings_search_ui: &CoreSettingsSearchUiState,
    terminal_ui: &CoreTerminalUiState,
    keybindings_ui: &CoreKeybindingsUiState,
    plugins_ui: &CorePluginsUiState,
    workspace_ui: &CoreWorkspaceUiState,
    settings_bundle_ui: &CoreSettingsBundleUiState,
    current_window_size: (u16, u16),
    keybindings_cfg: &KeybindingsConfig,
    keybinding_conflicts: &[KeybindingConflict],
    workspace_settings: &WorkspaceSettings,
    window_settings: &WindowSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    local_profiles: &LocalProfileCatalog,
    update_snapshot: &UpdateSnapshot,
    update_settings: &UpdateSettings,
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
    on_search_action: &CoreSettingsSearchCallback,
    on_terminal_action: &CoreTerminalCallback,
    on_keybindings_action: &CoreKeybindingsCallback,
    on_plugins_action: &CorePluginsCallback,
    on_workspace_action: &CoreWorkspaceCallback,
    on_update_action: &CoreUpdateCallback,
    on_settings_bundle_action: &CoreSettingsBundleCallback,
) -> AnyElement {
    if !modal_motion.presence_phase.is_mounted() {
        return div().into_any_element();
    }

    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = *view.motion;
    let i18n = view.i18n.as_ref();
    let effective_tab = resolve_active_settings_tab(active_tab, ui_extensions);
    let exiting = modal_motion.presence_phase.is_exiting();
    let presence_p = modal_motion.presence_progress.clamp(0.0, 1.0);

    let has_search_query = settings_search_ui.has_active_query();
    let search_results = has_search_query.then(|| {
        let search_ctx = search::make_search_context(
            view,
            ui_extensions,
            keybindings_cfg,
            keybinding_conflicts,
            workspace_settings,
            window_settings,
            ui_settings,
            log_config,
            log_dir,
            local_profiles,
            update_snapshot,
            update_settings,
        );
        settings_search_ui.evaluate(&search_ctx)
    });
    let showing_search_results = has_search_query && settings_search_ui.showing_results;

    let vp_metrics = view.viewport_metrics();
    let (modal_w, modal_h, nav_w) = compute_settings_modal_geometry(vp_metrics);
    let dm = comp.metrics;

    let search_hint = search_results.as_ref().map_or_else(
        || {
            if cfg!(target_os = "macos") {
                "⌘F".to_string()
            } else {
                "Ctrl+F".to_string()
            }
        },
        |r| r.total_all.to_string(),
    );
    let focus_search_cb = Rc::clone(on_search_action);
    let sel_search_cb = Rc::clone(on_search_action);
    let clear_search_cb = Rc::clone(on_search_action);
    let header_search = SearchInput::new(
        "settings-global-search",
        settings_search_ui.search_input.text().to_string(),
        IconName::Search,
        comp,
    )
    .state(&settings_search_ui.search_input)
    .placeholder(i18n.msg_shared(AppSettingsKey::SettingsSearchPlaceholder))
    .focused(settings_search_ui.search_focused)
    .disabled(exiting)
    .size(ControlSize::Sm)
    .clear_icon(IconName::Close)
    .clear_tooltip(i18n.msg_shared(AppSettingsKey::SettingsSearchClear))
    .result_count(search_hint)
    .motion(motion)
    .on_focus(move |window, cx| {
        focus_search_cb(
            CoreSettingsSearchAction::FocusSearch { select_all: false },
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_search_cb(
            CoreSettingsSearchAction::SetSearchSelection { anchor, cursor },
            window,
            cx,
        );
    })
    .on_clear(move |window, cx| {
        clear_search_cb(CoreSettingsSearchAction::ClearSearch, window, cx);
    });

    let close_sink = sink.clone();
    let header = div()
        .w_full()
        .flex_shrink_0()
        .px(ui_rem(dm.settings_header_px))
        .py(ui_rem(dm.settings_header_py))
        .border_b_1()
        .border_color(theme.divider_hairline)
        .flex()
        .items_center()
        .justify_between()
        .gap(ui_rem(12.0))
        .child(
            div()
                .flex_shrink_0()
                .text_size(ui_rem(14.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .whitespace_nowrap()
                .child(i18n.msg_shared(CoreKey::Preferences)),
        )
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(140.0))
                .max_w(ui_rem(340.0))
                .child(header_search),
        )
        .child(
            IconButton::new("settings-panel-close", IconName::Close, comp)
                .variant(ButtonVariant::Ghost)
                .box_size(28.0)
                .icon_size(ICON_TOOLBAR)
                .disabled(exiting)
                .tooltip_with_shortcut(i18n.msg_shared(AppSettingsKey::TooltipClose), "Esc")
                .motion(motion)
                .on_click(move |window, cx| close_sink(HostAction::CloseSettings, window, cx)),
        );

    // Grouped Left Navigation Rail (never wraps or collides even with 25+ plugins in EN/zh-CN).
    let mut appearance_tabs = Vec::new();
    let mut tools_tabs = Vec::new();
    let mut remote_tabs = Vec::new();
    let mut extension_tabs = Vec::new();
    for ptab in ui_extensions.settings_tabs() {
        match classify_settings_tab_group(ptab) {
            SettingsNavGroup::Appearance => appearance_tabs.push(ptab),
            SettingsNavGroup::Tools => tools_tabs.push(ptab),
            SettingsNavGroup::Remote => remote_tabs.push(ptab),
            SettingsNavGroup::Extensions => extension_tabs.push(ptab),
        }
    }

    let mut nav_scroll = div()
        .id("settings-nav-scroll")
        .flex_1()
        .min_w(ui_rem(0.0))
        .min_h(ui_rem(0.0))
        .w_full()
        .overflow_y_scroll()
        .px(ui_rem(8.0))
        .pt(ui_rem(6.0))
        .pb(ui_rem(12.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0));

    // General group (Core built-in Terminal, Keybindings, Workspace & Window tabs)
    let tab_badge_override = |tab_id: &str, default_badge: Option<String>| -> Option<String> {
        if let Some(ref res) = search_results {
            let cnt = res.tab_match_count(tab_id);
            (cnt > 0).then(|| cnt.to_string())
        } else {
            default_badge
        }
    };
    let tab_visible = |tab_id: &str| -> bool {
        search_results
            .as_ref()
            .is_none_or(|res| res.tab_match_count(tab_id) > 0)
    };

    if let Some(ref res) = search_results {
        let show_results_cb = Rc::clone(on_search_action);
        let results_badge = res.total_all.to_string();
        nav_scroll = nav_scroll.child(
            NavRailItem::new(
                "settings-nav-search-results",
                i18n.msg_shared(AppSettingsKey::SettingsSearchResultsTab),
                showing_search_results,
                comp,
            )
            .icon(IconSource::from(IconName::Search))
            .badge(results_badge)
            .disabled(exiting)
            .motion(motion)
            .on_click(move |window, cx| {
                show_results_cb(CoreSettingsSearchAction::ShowResults, window, cx);
            }),
        );
    }

    let term_label = i18n.msg_shared(CoreKey::TabTerminal);
    let keybindings_label = i18n.msg_shared(AppSettingsKey::TabKeybindings);
    let workspace_label = i18n.msg_shared(AppSettingsKey::TabWorkspace);
    let kb_conflict_badge =
        (!keybinding_conflicts.is_empty()).then(|| keybinding_conflicts.len().to_string());
    let mut general_items = Vec::new();
    if tab_visible(TAB_TERMINAL) {
        general_items.push(render_nav_item(
            TAB_TERMINAL,
            term_label,
            Some(IconSource::from(IconName::Terminal)),
            tab_badge_override(TAB_TERMINAL, None).as_deref(),
            !showing_search_results && effective_tab == TAB_TERMINAL,
            exiting,
            comp,
            motion,
            sink,
        ));
    }
    if tab_visible(TAB_KEYBINDINGS) {
        general_items.push(render_nav_item(
            TAB_KEYBINDINGS,
            keybindings_label,
            Some(IconSource::from(IconName::Command)),
            tab_badge_override(TAB_KEYBINDINGS, kb_conflict_badge).as_deref(),
            !showing_search_results && effective_tab == TAB_KEYBINDINGS,
            exiting,
            comp,
            motion,
            sink,
        ));
    }
    if tab_visible(TAB_WORKSPACE) {
        general_items.push(render_nav_item(
            TAB_WORKSPACE,
            workspace_label,
            Some(IconSource::from(IconName::AppWindow)),
            tab_badge_override(TAB_WORKSPACE, None).as_deref(),
            !showing_search_results && effective_tab == TAB_WORKSPACE,
            exiting,
            comp,
            motion,
            sink,
        ));
    }
    if !general_items.is_empty() {
        nav_scroll = nav_scroll.child(
            div()
                .w_full()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child(NavGroupHeader::new(
                    i18n.msg_shared(AppSettingsKey::PrefsGroupGeneral),
                    comp,
                ))
                .children(general_items),
        );
    }

    for (group, items) in [
        (SettingsNavGroup::Appearance, appearance_tabs),
        (SettingsNavGroup::Tools, tools_tabs),
        (SettingsNavGroup::Remote, remote_tabs),
        (SettingsNavGroup::Extensions, extension_tabs),
    ] {
        let visible_items: Vec<_> = items
            .into_iter()
            .filter(|ptab| tab_visible(&ptab.id))
            .collect();
        if visible_items.is_empty() {
            continue;
        }
        let mut section = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(ui_rem(2.0))
            .child(NavGroupHeader::new(i18n.msg_shared(group.i18n_key()), comp));
        for ptab in visible_items {
            let icon = ptab.icon_path.as_ref().map(|p| IconSource::from(p.clone()));
            let label = i18n.resolve_settings_tab_label(ptab);
            section = section.child(render_nav_item(
                &ptab.id,
                label,
                icon,
                tab_badge_override(&ptab.id, None).as_deref(),
                !showing_search_results && effective_tab == ptab.id,
                exiting,
                comp,
                motion,
                sink,
            ));
        }
        nav_scroll = nav_scroll.child(section);
    }

    // Pinned Plugins & About footer items so plugin management and updates are always 1 click away.
    let plugins_label = i18n.msg_shared(CoreKey::TabPlugins);
    let about_label = i18n.msg_shared(AppSettingsKey::TabAbout);
    let active_plugins = view
        .plugin_descriptors
        .iter()
        .filter(|p| p.state == PluginState::Active)
        .count();
    let plugin_badge = tab_badge_override(
        TAB_PLUGINS,
        (!view.plugin_descriptors.is_empty()).then(|| active_plugins.to_string()),
    );
    let about_badge = tab_badge_override(
        TAB_ABOUT,
        resolve_about_nav_badge(update_snapshot, update_settings),
    );
    let plugins_dim = search_results.is_some() && !tab_visible(TAB_PLUGINS);
    let about_dim = search_results.is_some() && !tab_visible(TAB_ABOUT);
    let nav_footer = div()
        .w_full()
        .flex_shrink_0()
        .p(ui_rem(dm.settings_footer_pad))
        .border_t_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(ui_rem(2.0))
        .child(
            div()
                .w_full()
                .when(plugins_dim, |d| d.opacity(0.48))
                .child(render_nav_item(
                    TAB_PLUGINS,
                    plugins_label,
                    Some(IconSource::from(IconName::Puzzle)),
                    plugin_badge.as_deref(),
                    !showing_search_results && effective_tab == TAB_PLUGINS,
                    exiting,
                    comp,
                    motion,
                    sink,
                )),
        )
        .child(
            div()
                .w_full()
                .when(about_dim, |d| d.opacity(0.48))
                .child(render_nav_item(
                    TAB_ABOUT,
                    about_label,
                    Some(IconSource::from(IconName::Pawsh)),
                    about_badge.as_deref(),
                    !showing_search_results && effective_tab == TAB_ABOUT,
                    exiting,
                    comp,
                    motion,
                    sink,
                )),
        );

    let left_rail = div()
        .w(px(nav_w))
        .h_full()
        .flex_shrink_0()
        .bg(theme.control_bg)
        .border_r_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(nav_scroll.smooth_scroll())
        .child(nav_footer);

    let active_highlight_anchor = settings_search_ui
        .highlighted_target
        .as_ref()
        .filter(|h| h.tab_id == effective_tab)
        .map(|h| h.anchor_id.as_str());
    let render_tab_body = |slug: &str, with_highlight: bool| -> AnyElement {
        let anchor = if with_highlight {
            active_highlight_anchor
        } else {
            None
        };
        let scroll_opt = with_highlight.then_some(&settings_search_ui.content_scroll);
        let vp_opt = with_highlight.then_some(&settings_search_ui.content_viewport_bounds);
        let pending_opt = with_highlight.then_some(&settings_search_ui.pending_anchor_scroll);
        match slug {
            TAB_TERMINAL => terminal_tab::render_terminal_tab_with_highlight(
                terminal_ui,
                local_profiles,
                view.terminal_settings,
                ui_settings,
                log_config,
                log_dir,
                i18n,
                theme,
                &motion,
                on_terminal_action,
                anchor,
                scroll_opt,
                vp_opt,
                pending_opt,
            ),
            TAB_KEYBINDINGS => keybindings_tab::render_keybindings_tab(
                keybindings_ui,
                view.commands,
                keybindings_cfg,
                keybinding_conflicts,
                i18n,
                theme,
                &motion,
                on_keybindings_action,
            ),
            TAB_WORKSPACE => {
                let all_tb_buttons =
                    crate::workbench::titlebar::all_titlebar_buttons(ui_extensions);
                workspace_tab::render_workspace_tab_with_highlight(
                    workspace_ui,
                    workspace_settings,
                    window_settings,
                    current_window_size,
                    ui_settings.active_sessions_display,
                    ui_settings.resolved_ui_scale(),
                    ui_settings.ui_density,
                    &all_tb_buttons,
                    &ui_settings.hidden_titlebar_buttons,
                    ui_extensions.dockable_side_panels(),
                    &ui_settings.plugin_panel_docks,
                    &view.terminal_settings.audio_bell,
                    i18n,
                    theme,
                    &motion,
                    on_workspace_action,
                    anchor,
                    scroll_opt,
                    vp_opt,
                    pending_opt,
                )
            }
            TAB_ABOUT | TAB_UPDATES => about_tab::render_about_tab_with_highlight(
                update_snapshot,
                update_settings,
                active_plugins,
                view.plugin_descriptors.len(),
                settings_bundle_ui,
                i18n,
                theme,
                &motion,
                on_update_action,
                on_settings_bundle_action,
                anchor,
                scroll_opt,
                vp_opt,
                pending_opt,
            ),
            TAB_PLUGINS => plugins_tab::render_plugins_tab(
                plugins_ui,
                view.plugin_descriptors,
                i18n,
                theme,
                &motion,
                sink,
                on_plugins_action,
            ),
            other => ui_extensions
                .render_settings_tab(other, view, sink)
                .unwrap_or_else(|| {
                    terminal_tab::render_terminal_tab(
                        terminal_ui,
                        local_profiles,
                        view.terminal_settings,
                        ui_settings,
                        log_config,
                        log_dir,
                        i18n,
                        theme,
                        &motion,
                        on_terminal_action,
                    )
                }),
        }
    };

    let content_px = if vp_metrics.scale.to_design(modal_w) < 640.0 {
        16.0
    } else {
        22.0
    };
    let build_scroll_pane = |scroll_id: ElementId, slug: &str, primary: bool| {
        let (page_icon, page_title) = resolve_settings_page_header(slug, ui_extensions, i18n);
        let mut page_header = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .pb(ui_rem(dm.settings_page_hdr_pb))
            .mb(ui_rem(dm.settings_page_hdr_mb))
            .border_b_1()
            .border_color(theme.divider_hairline)
            .flex()
            .items_center()
            .gap(ui_rem(8.0));
        if let Some(ic) = page_icon {
            page_header = page_header.child(Icon::new(ic, 15.0, theme.accent));
        }
        page_header = page_header.child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(page_title),
        );

        let context_banner = primary
            .then_some(search_results.as_ref())
            .flatten()
            .map(|res| {
                search::render_search_context_banner(
                    slug,
                    res,
                    settings_search_ui.highlighted_target.as_ref(),
                    i18n,
                    theme,
                    &motion,
                    on_search_action,
                )
            });

        let vp_probe = primary.then(|| {
            let vp_cell = Rc::clone(&settings_search_ui.content_viewport_bounds);
            canvas(
                move |bounds, _, _| {
                    vp_cell.set(Some(bounds));
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0()
        });

        let scroll_div = div()
            .id(scroll_id)
            .relative()
            .size_full()
            .min_h(ui_rem(0.0))
            .min_w(ui_rem(0.0))
            .overflow_y_scroll()
            .px(ui_rem(content_px))
            .py(ui_rem(dm.settings_content_py))
            .children(vp_probe)
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .max_w(ui_rem(SETTINGS_CONTENT_MAX_WIDTH))
                    .mx_auto()
                    .child(page_header)
                    .children(context_banner)
                    .child(render_tab_body(slug, primary)),
            );

        if primary {
            scroll_div.smooth_scroll_with(&settings_search_ui.content_scroll)
        } else {
            scroll_div.smooth_scroll()
        }
    };

    let page_transition = modal_motion.page_transition;
    let content_pane = if showing_search_results && let Some(ref res) = search_results {
        search::render_settings_search_pane(
            settings_search_ui,
            res,
            content_px,
            SETTINGS_CONTENT_MAX_WIDTH,
            i18n,
            theme,
            &motion,
            on_search_action,
        )
    } else {
        let incoming_scroll = build_scroll_pane(
            ElementId::from(("settings-panel-scroll", settings_tab_id_hash(effective_tab))),
            effective_tab,
            true,
        );

        if let Some(outgoing_slug) = page_transition.outgoing()
            && outgoing_slug.as_str() != effective_tab
        {
            let out_scroll = build_scroll_pane(
                ElementId::from((
                    "settings-panel-scroll-out",
                    settings_tab_id_hash(outgoing_slug),
                )),
                outgoing_slug,
                false,
            );
            let out_y = page_transition.outgoing_offset(SETTINGS_TAB_SLIDE_Y, &motion);
            let out_alpha = page_transition.outgoing_opacity();
            let in_y = page_transition.incoming_offset(SETTINGS_TAB_SLIDE_Y, &motion);
            let in_alpha = page_transition.incoming_opacity();

            div()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .overflow_hidden()
                .child(div().absolute().inset_0().overflow_hidden().child(
                    PrepaintMotionElement::new(
                        out_scroll.opacity(out_alpha),
                        point(px(0.0), px(out_y)),
                        true,
                    ),
                ))
                .child(
                    div()
                        .size_full()
                        .overflow_hidden()
                        .child(PrepaintMotionElement::new(
                            incoming_scroll.opacity(in_alpha),
                            point(px(0.0), px(in_y)),
                            true,
                        )),
                )
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(incoming_scroll)
                .into_any_element()
        }
    };

    let mut modal_card = div()
        .id("pawsh-settings-panel")
        .relative()
        .w(px(modal_w))
        .h(px(modal_h))
        .rounded(ui_rem(comp.radius_lg))
        .when(!comp.acrylic_blur, |d| d.bg(theme.modal_bg))
        .border_1()
        .border_color(theme.overlay_border)
        .shadow(comp.modal_shadow(&motion))
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_color(theme.text)
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, theme.modal_bg, comp)
                .radius(comp.radius_lg),
        )
        .when(!comp.acrylic_blur, |d| {
            d.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(1.0))
                    .bg(comp.specular_rim),
            )
        })
        .child(header)
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .overflow_hidden()
                .child(left_rail)
                .child(content_pane),
        );

    if !exiting {
        let blur_global_search = settings_search_ui.search_focused;
        let blur_font_input = terminal_ui.font_input_focused;
        let blur_font_features = terminal_ui.font_features_focused;
        let blur_bell_path = terminal_ui.audio_bell_path_focused;
        let blur_term_input = terminal_ui.term_focused;
        let blur_word_separators = terminal_ui.word_separators_focused;
        let blur_log_dir = terminal_ui.log_dir_focused;
        let blur_working_dir = terminal_ui.working_dir_focused;
        let blur_plugins_search = plugins_ui.search_focused;
        let cb_search_blur = on_search_action.clone();
        let cb_blur = on_terminal_action.clone();
        let cb_plugins_blur = on_plugins_action.clone();
        modal_card = modal_card
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                if blur_global_search {
                    cb_search_blur(CoreSettingsSearchAction::BlurSearch, window, cx);
                }
                if blur_font_input {
                    cb_blur(CoreTerminalAction::SetFontInputFocus(false), window, cx);
                }
                if blur_log_dir {
                    cb_blur(CoreTerminalAction::SetLogDirInputFocus(false), window, cx);
                }
                if blur_working_dir {
                    cb_blur(
                        CoreTerminalAction::SetWorkingDirInputFocus(false),
                        window,
                        cx,
                    );
                }
                if blur_plugins_search {
                    cb_plugins_blur(CorePluginsAction::BlurSearch, window, cx);
                }
                if (blur_font_features || blur_bell_path || blur_term_input || blur_word_separators)
                    && let Some(handler) = cx.try_global::<TerminalAdvancedActionHandler>().cloned()
                {
                    if blur_font_features {
                        (handler.0)(
                            TerminalAdvancedAction::SetFontFeaturesInputFocus(false),
                            window,
                            cx,
                        );
                    }
                    if blur_bell_path {
                        (handler.0)(
                            TerminalAdvancedAction::SetAudioBellPathInputFocus(false),
                            window,
                            cx,
                        );
                    }
                    if blur_term_input {
                        (handler.0)(TerminalAdvancedAction::SetTermInputFocus(false), window, cx);
                    }
                    if blur_word_separators {
                        (handler.0)(
                            TerminalAdvancedAction::SetWordSeparatorsInputFocus(false),
                            window,
                            cx,
                        );
                    }
                }
            })
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }

    let travel_y = if motion.should_animate_overlay() && motion.page_slide_motion {
        MotionTokens::DEFAULT.slide_md * (1.0 - presence_p)
    } else {
        0.0
    };
    let animated_card = PrepaintMotionElement::new(
        modal_card.opacity(presence_p),
        point(px(0.0), px(travel_y)),
        false,
    );

    let mut scrim = div()
        .id("pawsh-settings-scrim")
        .absolute()
        .inset_0()
        .bg(theme.modal_scrim.alpha(theme.modal_scrim.a * presence_p))
        .flex()
        .items_center()
        .justify_center()
        .child(animated_card);

    if !exiting {
        let scrim_left_sink = sink.clone();
        let scrim_right_sink = sink.clone();
        scrim = scrim
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                scrim_left_sink(HostAction::CloseSettings, window, cx);
            })
            .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                cx.stop_propagation();
                scrim_right_sink(HostAction::CloseSettings, window, cx);
            })
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }

    scrim.into_any_element()
}

/// Backward-compatible alias for [`render_core_settings_modal`].
#[allow(
    clippy::too_many_arguments,
    reason = "backward-compatible alias forwards all preferences modal render parameters"
)]
pub fn render_core_settings_drawer(
    active_tab: &str,
    modal_motion: &SettingsModalMotion<'_>,
    settings_search_ui: &CoreSettingsSearchUiState,
    terminal_ui: &CoreTerminalUiState,
    keybindings_ui: &CoreKeybindingsUiState,
    plugins_ui: &CorePluginsUiState,
    workspace_ui: &CoreWorkspaceUiState,
    settings_bundle_ui: &CoreSettingsBundleUiState,
    current_window_size: (u16, u16),
    keybindings_cfg: &KeybindingsConfig,
    keybinding_conflicts: &[KeybindingConflict],
    workspace_settings: &WorkspaceSettings,
    window_settings: &WindowSettings,
    ui_settings: &UiSettings,
    log_config: &LogConfig,
    log_dir: &Path,
    local_profiles: &LocalProfileCatalog,
    update_snapshot: &UpdateSnapshot,
    update_settings: &UpdateSettings,
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
    on_search_action: &CoreSettingsSearchCallback,
    on_terminal_action: &CoreTerminalCallback,
    on_keybindings_action: &CoreKeybindingsCallback,
    on_plugins_action: &CorePluginsCallback,
    on_workspace_action: &CoreWorkspaceCallback,
    on_update_action: &CoreUpdateCallback,
    on_settings_bundle_action: &CoreSettingsBundleCallback,
) -> AnyElement {
    render_core_settings_modal(
        active_tab,
        modal_motion,
        settings_search_ui,
        terminal_ui,
        keybindings_ui,
        plugins_ui,
        workspace_ui,
        settings_bundle_ui,
        current_window_size,
        keybindings_cfg,
        keybinding_conflicts,
        workspace_settings,
        window_settings,
        ui_settings,
        log_config,
        log_dir,
        local_profiles,
        update_snapshot,
        update_settings,
        view,
        ui_extensions,
        sink,
        on_search_action,
        on_terminal_action,
        on_keybindings_action,
        on_plugins_action,
        on_workspace_action,
        on_update_action,
        on_settings_bundle_action,
    )
}

fn resolve_settings_page_header(
    slug: &str,
    ui_extensions: &UiExtensionRegistry,
    i18n: &pawsh_core::I18nSnapshot,
) -> (Option<IconSource>, SharedString) {
    match slug {
        TAB_TERMINAL => (
            Some(IconSource::from(IconName::Terminal)),
            i18n.msg_shared(CoreKey::TabTerminal),
        ),
        TAB_KEYBINDINGS => (
            Some(IconSource::from(IconName::Command)),
            i18n.msg_shared(AppSettingsKey::TabKeybindings),
        ),
        TAB_WORKSPACE => (
            Some(IconSource::from(IconName::AppWindow)),
            i18n.msg_shared(AppSettingsKey::TabWorkspace),
        ),
        TAB_PLUGINS => (
            Some(IconSource::from(IconName::Puzzle)),
            i18n.msg_shared(CoreKey::TabPlugins),
        ),
        TAB_ABOUT | TAB_UPDATES => (
            Some(IconSource::from(IconName::Pawsh)),
            i18n.msg_shared(AppSettingsKey::TabAbout),
        ),
        other => ui_extensions
            .settings_tabs()
            .iter()
            .find(|t| t.id == other)
            .map_or_else(
                || {
                    (
                        Some(IconSource::from(IconName::Puzzle)),
                        SharedString::new(other),
                    )
                },
                |t| {
                    (
                        t.icon_path.as_ref().map(|p| IconSource::from(p.clone())),
                        i18n.resolve_settings_tab_label(t),
                    )
                },
            ),
    }
}

fn resolve_about_nav_badge(
    update_snapshot: &UpdateSnapshot,
    update_settings: &UpdateSettings,
) -> Option<String> {
    if !update_snapshot.is_auto_updater_enabled() {
        return None;
    }
    match &update_snapshot.status {
        UpdateStatus::Available(rel) if !update_settings.is_version_skipped(&rel.version) => {
            Some(format!("v{}", rel.version))
        }
        UpdateStatus::ReadyToInstall(prep) => Some(format!("v{}", prep.release.version)),
        _ => None,
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI nav item renderer receives independent display, state, theme, and sink parameters"
)]
fn render_nav_item(
    tab_id: &str,
    label: SharedString,
    icon: Option<IconSource>,
    trailing_badge: Option<&str>,
    active: bool,
    disabled: bool,
    comp: &pawsh_components::ComponentTheme,
    motion: pawsh_motion::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let target_tab = tab_id.to_string();
    let click_sink = sink.clone();
    let mut item = NavRailItem::new(
        ElementId::from(("settings-nav", settings_tab_id_hash(tab_id))),
        label,
        active,
        comp,
    )
    .disabled(disabled)
    .motion(motion)
    .on_click(move |window, cx| {
        click_sink(HostAction::OpenSettingsTab(target_tab.clone()), window, cx);
    });

    if let Some(ic) = icon {
        item = item.icon(ic);
    }
    if let Some(badge) = trailing_badge {
        item = item.badge(badge.to_string());
    }

    item.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::size;
    use pawsh_core::PluginId;
    use pawsh_ui::UiScale;

    fn sample_tab(id: &str, priority: i32) -> SettingsTabDescriptor {
        SettingsTabDescriptor {
            id: id.to_string(),
            owner: PluginId::from("pawsh.test"),
            label: id.to_string(),
            icon_path: None,
            priority,
        }
    }

    #[test]
    fn modal_geometry_adapts_cleanly_from_min_window_to_desktop() {
        let m = |w: f32, h: f32, s: f32| {
            compute_settings_modal_geometry(ViewportScaleMetrics::new(
                size(px(w), px(h)),
                UiScale::new(s),
            ))
        };
        let (w_min, h_min, nav_min) = m(720.0, 480.0, 1.0);
        assert_eq!(w_min, 656.0);
        assert_eq!(h_min, 408.0);
        assert_eq!(nav_min, SETTINGS_NAV_COMPACT_WIDTH);

        let (w_desk, h_desk, nav_desk) = m(1280.0, 820.0, 1.0);
        assert_eq!(w_desk, SETTINGS_MODAL_MAX_WIDTH);
        assert_eq!(h_desk, SETTINGS_MODAL_MAX_HEIGHT);
        assert_eq!(nav_desk, SETTINGS_NAV_WIDTH);

        // Zero viewport falls back cleanly to defaults.
        let (w_def, h_def, nav_def) = m(0.0, 0.0, 1.0);
        assert_eq!(w_def, SETTINGS_PANEL_WIDTH);
        assert_eq!(h_def, SETTINGS_MODAL_DEFAULT_HEIGHT);
        assert_eq!(nav_def, SETTINGS_NAV_WIDTH);

        // Scaled geometry grows proportionally and stays clamped inside smaller viewports.
        let (w_big, h_big, nav_big) = m(1920.0, 1200.0, 1.5);
        assert_eq!(w_big, SETTINGS_MODAL_MAX_WIDTH * 1.5);
        assert_eq!(h_big, SETTINGS_MODAL_MAX_HEIGHT * 1.5);
        assert_eq!(nav_big, SETTINGS_NAV_WIDTH * 1.5);

        let (w_clamped, h_clamped, nav_clamped) = m(1000.0, 700.0, 1.5);
        assert_eq!(w_clamped, 960.0);
        assert_eq!(h_clamped, 628.0);
        assert!(nav_clamped <= w_clamped * 0.34 + 0.01);
    }

    #[test]
    fn plugin_tabs_classify_into_expected_nav_groups() {
        assert_eq!(
            classify_settings_tab_group(&sample_tab("themes", 10)),
            SettingsNavGroup::Appearance
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("acrylic", 30)),
            SettingsNavGroup::Appearance
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("motion", 35)),
            SettingsNavGroup::Appearance
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("minimap", 44)),
            SettingsNavGroup::Appearance
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("intellisense", 45)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("tabs", 42)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("search", 64)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("notifications", 68)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("cloud_sync", 68)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("shortcuts_hud", 46)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("triggers", 60)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("recorder", 62)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("ai", 70)),
            SettingsNavGroup::Tools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("env_isolation", 45)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("serial", 55)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("telnet", 56)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("containers", 57)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("mosh", 58)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("mux", 59)),
            SettingsNavGroup::Remote
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("third_party_tool", 80)),
            SettingsNavGroup::Extensions
        );
    }

    #[test]
    fn resolve_active_settings_tab_routes_about_and_updates_alias() {
        let ui_ext = UiExtensionRegistry::new();
        assert_eq!(resolve_active_settings_tab(TAB_ABOUT, &ui_ext), TAB_ABOUT);
        assert_eq!(resolve_active_settings_tab(TAB_UPDATES, &ui_ext), TAB_ABOUT);
        assert_eq!(
            resolve_active_settings_tab("missing_plugin_tab", &ui_ext),
            TAB_TERMINAL
        );
    }

    #[test]
    fn about_nav_badge_hidden_for_linux_apt_and_other_linux_installs() {
        use crate::updater::{
            DEFAULT_GITHUB_REPO, InstallKind, PreparedUpdate, ReleaseAsset, ReleaseInfo,
            RuntimePlatform,
        };
        use std::path::PathBuf;

        let settings = UpdateSettings::default();
        let make_release = |ver: &str| ReleaseInfo {
            version: ver.to_string(),
            tag: format!("v{ver}"),
            prerelease: false,
            published_at: "2026-12-20T10:00:00Z".to_string(),
            release_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases/tag/v{ver}"),
            checksums_url: None,
            notes: None,
            notes_zh_cn: None,
            assets: Vec::new(),
        };
        let make_snap = |platform, install_kind, status| UpdateSnapshot {
            current_version: "0.2.0".to_string(),
            platform,
            install_kind,
            repo: DEFAULT_GITHUB_REPO.to_string(),
            releases_url: format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases"),
            status,
            banner_dismissed_version: None,
            rollback_notice: None,
        };

        let linux = RuntimePlatform {
            os: "linux",
            arch: "x86_64",
            target: "x86_64-unknown-linux-gnu",
        };
        // Linux AppImage & standalone Tarball show the About nav badge!
        for enabled_kind in [InstallKind::LinuxAppImage, InstallKind::LinuxTarball] {
            let avail = make_snap(
                linux,
                enabled_kind,
                UpdateStatus::Available(Box::new(make_release("0.3.0"))),
            );
            assert_eq!(
                resolve_about_nav_badge(&avail, &settings).as_deref(),
                Some("v0.3.0")
            );
        }

        // Package-managed Linux installs hide the About nav badge.
        for kind in [
            InstallKind::LinuxFlatpak,
            InstallKind::LinuxDeb,
            InstallKind::LinuxRpm,
            InstallKind::LinuxAur,
            InstallKind::LinuxNix,
        ] {
            let avail = make_snap(
                linux,
                kind,
                UpdateStatus::Available(Box::new(make_release("0.3.0"))),
            );
            assert_eq!(resolve_about_nav_badge(&avail, &settings), None);

            let ready = make_snap(
                linux,
                kind,
                UpdateStatus::ReadyToInstall(Box::new(PreparedUpdate {
                    release: make_release("0.3.0"),
                    asset: ReleaseAsset {
                        os: "linux".into(),
                        arch: "x86_64".into(),
                        target: "x86_64-unknown-linux-gnu".into(),
                        format: "deb".into(),
                        filename: "Pawsh-0.3.0-linux-x86_64.deb".into(),
                        primary: false,
                        size: 100,
                        sha256: None,
                        url: "https://github.com/laolarou726/Pawsh/releases/download/v0.3.0/f"
                            .into(),
                    },
                    downloaded_path: PathBuf::from("/tmp/f.deb"),
                    install_kind: kind,
                    sha256_verified: true,
                    manual_notice: None,
                })),
            );
            assert_eq!(resolve_about_nav_badge(&ready, &settings), None);
        }

        let win = RuntimePlatform {
            os: "windows",
            arch: "x86_64",
            target: "x86_64-pc-windows-msvc",
        };
        let win_avail = make_snap(
            win,
            InstallKind::WindowsInstaller,
            UpdateStatus::Available(Box::new(make_release("0.3.0"))),
        );
        assert_eq!(
            resolve_about_nav_badge(&win_avail, &settings).as_deref(),
            Some("v0.3.0")
        );

        let mac = RuntimePlatform {
            os: "macos",
            arch: "arm64",
            target: "aarch64-apple-darwin",
        };
        let mac_avail = make_snap(
            mac,
            InstallKind::MacOsAppBundle,
            UpdateStatus::Available(Box::new(make_release("0.3.0"))),
        );
        assert_eq!(
            resolve_about_nav_badge(&mac_avail, &settings).as_deref(),
            Some("v0.3.0")
        );
    }
}
