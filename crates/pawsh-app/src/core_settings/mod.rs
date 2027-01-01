//! Core floating responsive Preferences modal with a grouped collapsible Left Navigation
//! Rail (`General` with sub-section trees, `Appearance`, `Terminal & Tools`, `Workflow`,
//! `SSH & Transfers`, `Protocols & Containers`, `Extensions` + pinned `Plugins` & `About`
//! footer), pinned page header with breadcrumbs & in-page category filters, and native
//! virtualized scrolling for large lists.
//!
//! Designed to scale cleanly to 13–30+ plugin settings tabs in both English and `zh-CN`
//! with zero text overlap, zero horizontal clipping, and zero PTY resize storms.

use pawsh_ui::ui_rem;
pub mod about_tab;
pub mod history_section;
pub mod keybindings_tab;
pub mod panel_positions_section;
pub mod plugin_browser;
pub mod plugin_permission_modal;
pub mod plugins_tab;
pub mod profile_editor;
pub mod search;
pub mod settings_bundle_ui;
mod shell_integration_section;
pub mod sub_menu;
pub mod terminal_emulation_section;
pub mod terminal_tab;
pub mod workspace_tab;

use crate::i18n::AppSettingsKey;
use crate::updater::{UpdateSnapshot, UpdateStatus};
use crate::workbench::a11y::{
    A11Y_NODE_SETTINGS_CLOSE, A11Y_NODE_SETTINGS_CONTENT, A11Y_NODE_SETTINGS_NAV,
};
pub use about_tab::{AboutSettingsCategory, CoreUpdateAction, CoreUpdateCallback};
use gpui_kit::{
    AnyElement, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, canvas, div, point, px,
};
pub use keybindings_tab::{
    CoreKeybindingsAction, CoreKeybindingsCallback, CoreKeybindingsUiState, KeybindingsFilterMode,
    TAB_KEYBINDINGS,
};
use pawsh_components::{
    ButtonVariant, Chip, ControlSize, GroupRowPosition, Icon, IconButton, IconSource,
    NavGroupHeader, NavRailItem, SearchInput, Tone,
};
use pawsh_config::{
    KeybindingConflict, KeybindingsConfig, LogConfig, UiSettings, UpdateSettings, WindowSettings,
    WorkspaceSettings,
};
use pawsh_core::CoreKey;
use pawsh_motion::{
    MotionTokens, PageTransitionController, PrepaintMotionElement, PresencePhase, SmoothScrollExt,
    lerp_hsla, with_hover_motion,
};
use pawsh_plugin_api::{HostAction, PluginState, SettingsTabDescriptor};
use pawsh_term::LocalProfileCatalog;
use pawsh_ui::icons::{ICON_SM, ICON_TOOLBAR, IconName};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, BackdropQualityTier, HostActionSink, I18nUiExt,
    UiExtensionRegistry, ViewportScaleMetrics, WhenExt, WorkspaceRenderView,
};
pub use plugin_browser::{
    CapabilityRiskUi, CatalogPluginUi, ExternalBrowserSubTab, ExternalCapabilityUiItem,
    ExternalPluginBrowserState, InstalledExternalPluginUi, PendingPluginPermissionModal,
    PluginBrowserAction, PluginRuntimeBadgeKind, PluginSignatureBadge, PluginsManagerTabMode,
    render_external_plugins_browser,
};
pub use plugin_permission_modal::{PluginPermissionModalProps, render_plugin_permission_modal};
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
use std::cell::Cell;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::rc::Rc;
pub use sub_menu::{SettingsSubSection, tab_has_sub_menu};
pub use terminal_tab::{
    CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState, TerminalAdvancedAction,
    TerminalAdvancedActionHandler, TerminalSettingsCategory, apply_terminal_advanced_action,
};
pub use workspace_tab::{
    CoreWorkspaceAction, CoreWorkspaceCallback, CoreWorkspaceUiState, TAB_WORKSPACE,
    WorkspaceSettingsCategory,
};

/// Default logical width of Core's floating Preferences modal (for callers referencing it).
pub const SETTINGS_PANEL_WIDTH: f32 = 800.0;
const SETTINGS_MODAL_MIN_WIDTH: f32 = 640.0;
const SETTINGS_MODAL_MAX_WIDTH: f32 = 880.0;
const SETTINGS_MODAL_DEFAULT_HEIGHT: f32 = 620.0;
const SETTINGS_MODAL_MIN_HEIGHT: f32 = 400.0;
const SETTINGS_MODAL_MAX_HEIGHT: f32 = 720.0;
const SETTINGS_NAV_WIDTH: f32 = 216.0;
const SETTINGS_NAV_COMPACT_WIDTH: f32 = 192.0;
const SETTINGS_NAV_NARROW_WIDTH: f32 = 156.0;
const SETTINGS_CONTENT_MAX_WIDTH: f32 = 620.0;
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
/// Canonical slug for Core's fallback `AI & MCP` tab shown only when `pawsh.ai` is inactive.
pub const TAB_AI_MCP: &str = "ai_mcp";

/// Returns `true` when the `pawsh.ai` plugin has registered its `"ai"` settings tab.
#[inline]
#[must_use]
pub(crate) fn is_ai_plugin_tab_registered(ui_extensions: &UiExtensionRegistry) -> bool {
    ui_extensions.settings_tabs().iter().any(|t| t.id == "ai")
}

/// Unified logical & visual section group in the Preferences left navigation rail and search results.
///
/// Splits 25–30+ plugin tabs into scannable collapsible buckets (`<= 7` items per group) whose
/// labels stay 100% consistent between the left rail and Settings Search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SettingsNavGroup {
    Appearance = 0,
    AiAgents = 1,
    TerminalTools = 2,
    Workflow = 3,
    SshTransfers = 4,
    ProtocolsSecurity = 5,
    Extensions = 6,
}

impl SettingsNavGroup {
    pub const ALL: [Self; 7] = [
        Self::Appearance,
        Self::AiAgents,
        Self::TerminalTools,
        Self::Workflow,
        Self::SshTransfers,
        Self::ProtocolsSecurity,
        Self::Extensions,
    ];

    #[inline]
    const fn id(self) -> u8 {
        self as u8
    }

    pub(crate) const fn i18n_key(self) -> AppSettingsKey {
        match self {
            Self::Appearance => AppSettingsKey::PrefsGroupAppearance,
            Self::AiAgents => AppSettingsKey::PrefsGroupAiAgents,
            Self::TerminalTools => AppSettingsKey::PrefsGroupTools,
            Self::Workflow => AppSettingsKey::PrefsGroupWorkflow,
            Self::SshTransfers => AppSettingsKey::PrefsGroupSshTransfers,
            Self::ProtocolsSecurity => AppSettingsKey::PrefsGroupProtocols,
            Self::Extensions => AppSettingsKey::PrefsGroupExtensions,
        }
    }
}

/// Classifies a plugin-contributed [`SettingsTabDescriptor`] into its left-rail & search group.
#[must_use]
pub fn classify_settings_tab_group(tab: &SettingsTabDescriptor) -> SettingsNavGroup {
    match tab.id.as_str() {
        "themes" | "colors" | "acrylic" | "motion" | "minimap" | "status_bar" => {
            SettingsNavGroup::Appearance
        }
        "ai" => SettingsNavGroup::AiAgents,
        "highlighter" | "intellisense" | "command_blocks" | "telemetry" | "search" | "recorder"
        | "mux" => SettingsNavGroup::TerminalTools,
        "tabs" | "notifications" | "quick_launch" | "history_panel" | "cloud_sync"
        | "shortcuts_hud" | "triggers" => SettingsNavGroup::Workflow,
        "ssh" | "ssh_tunnels" | "scp" | "sftp" => SettingsNavGroup::SshTransfers,
        "env_isolation" | "serial" | "telnet" | "containers" | "mosh" | "vnc" | "rdp" => {
            SettingsNavGroup::ProtocolsSecurity
        }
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
    let mut buckets: [Vec<&str>; 7] = Default::default();
    for ptab in ui_extensions.settings_tabs() {
        let idx = usize::from(classify_settings_tab_group(ptab).id());
        buckets[idx].push(ptab.id.as_str());
    }
    if !is_ai_plugin_tab_registered(ui_extensions) {
        buckets[usize::from(SettingsNavGroup::AiAgents.id())].push(TAB_AI_MCP);
    }
    let total_plugins: usize = buckets.iter().map(Vec::len).sum();
    let mut out = Vec::with_capacity(5 + total_plugins);
    out.push(TAB_TERMINAL);
    out.push(TAB_KEYBINDINGS);
    out.push(TAB_WORKSPACE);
    for bucket in buckets {
        out.extend(bucket);
    }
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
    if requested == TAB_AI_MCP {
        return if is_ai_plugin_tab_registered(ui_extensions) {
            "ai"
        } else {
            TAB_AI_MCP
        };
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

    let settings_focus = settings_search_ui.focused_a11y_node;
    let nav_a11y_focused = settings_focus == Some(A11Y_NODE_SETTINGS_NAV);
    let layout_mode = ui_settings.settings_layout_mode;
    let layout_switcher = sub_menu::render_layout_mode_switcher(
        layout_mode,
        exiting,
        i18n,
        comp,
        motion,
        on_workspace_action,
    );
    let close_sink = sink.clone();
    let close_tip = i18n.msg_shared(AppSettingsKey::TooltipClose);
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
        .gap(ui_rem(10.0))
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
                .min_w(ui_rem(120.0))
                .max_w(ui_rem(300.0))
                .child(header_search),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .child(layout_switcher)
                .child(
                    IconButton::new("settings-panel-close", IconName::Close, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(28.0)
                        .icon_size(ICON_TOOLBAR)
                        .disabled(exiting)
                        .a11y_label(close_tip.clone())
                        .focus_ring(settings_focus == Some(A11Y_NODE_SETTINGS_CLOSE))
                        .tooltip_with_shortcut(close_tip, "Esc")
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(HostAction::CloseSettings, window, cx);
                        }),
                ),
        );

    // Synchronize the active multi-section tab's sub-category (and drilled sub-section in
    // Sub-menu mode) if a search jump targets an anchor outside the current view.
    let active_highlight_target = settings_search_ui
        .highlighted_target
        .as_ref()
        .filter(|h| h.tab_id == effective_tab);
    if let Some(target) = active_highlight_target {
        if layout_mode.is_sub_menu() {
            let covers_anchor = settings_search_ui
                .active_sub_section_for_tab(effective_tab)
                .is_some_and(|sub| sub.includes_anchor(&target.anchor_id));
            if !covers_anchor {
                let plugin_subs = if tab_has_sub_menu(effective_tab)
                    || effective_tab == TAB_KEYBINDINGS
                    || effective_tab == TAB_AI_MCP
                {
                    Vec::new()
                } else {
                    ui_extensions.settings_sub_sections(effective_tab, view)
                };
                if let Some(sub) = SettingsSubSection::for_search_target_with_plugins(
                    effective_tab,
                    Some(&target.anchor_id),
                    false,
                    &plugin_subs,
                ) {
                    settings_search_ui.enter_sub_section(sub);
                } else if matches!(effective_tab, TAB_ABOUT | TAB_UPDATES) {
                    // Overview-resident About anchors (`hero`, `build_info`, `links`) live on Level 1.
                    settings_search_ui.exit_sub_section();
                }
            }
        }
        match effective_tab {
            TAB_TERMINAL => {
                let cur = settings_search_ui.terminal_category.get();
                if !cur.includes_anchor(&target.anchor_id) {
                    settings_search_ui
                        .terminal_category
                        .set(TerminalSettingsCategory::for_anchor(&target.anchor_id));
                }
            }
            TAB_WORKSPACE => {
                let cur = settings_search_ui.workspace_category.get();
                if !cur.includes_anchor(&target.anchor_id) {
                    settings_search_ui
                        .workspace_category
                        .set(WorkspaceSettingsCategory::for_anchor(&target.anchor_id));
                }
            }
            TAB_ABOUT | TAB_UPDATES => {
                let cur = settings_search_ui.about_category.get();
                if !cur.includes_anchor(&target.anchor_id) {
                    settings_search_ui
                        .about_category
                        .set(AboutSettingsCategory::for_anchor(&target.anchor_id));
                }
            }
            _ => {}
        }
    }
    let active_term_cat = settings_search_ui.terminal_category.get();
    let active_ws_cat = settings_search_ui.workspace_category.get();
    let active_about_cat = settings_search_ui.about_category.get();
    let nav_cells = settings_search_ui.nav_cells();

    // Grouped collapsible Left Navigation Rail (never wraps or collides even with 30+ plugins).
    let ai_plugin_registered = is_ai_plugin_tab_registered(ui_extensions);
    let mut plugin_buckets: [Vec<&SettingsTabDescriptor>; 7] = Default::default();
    for ptab in ui_extensions.settings_tabs() {
        let idx = usize::from(classify_settings_tab_group(ptab).id());
        plugin_buckets[idx].push(ptab);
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
        let is_term_active = !showing_search_results && effective_tab == TAB_TERMINAL;
        general_items.push(render_nav_item(
            TAB_TERMINAL,
            term_label,
            Some(IconSource::from(IconName::Terminal)),
            tab_badge_override(TAB_TERMINAL, None).as_deref(),
            is_term_active,
            exiting,
            comp,
            motion,
            sink,
        ));
        if is_term_active && search_results.is_none() && layout_mode.is_flat() {
            let sub_items: Vec<(SharedString, IconName, bool, TerminalSettingsCategory)> =
                TerminalSettingsCategory::SUB_CATEGORIES
                    .into_iter()
                    .map(|cat| {
                        (
                            i18n.msg_shared(cat.label_key()),
                            cat.icon(),
                            active_term_cat == cat,
                            cat,
                        )
                    })
                    .collect();
            general_items.push(render_nav_sub_tree(
                "term",
                &sub_items,
                &settings_search_ui.terminal_category,
                &settings_search_ui.content_scroll,
                active_highlight_target.is_some(),
                exiting,
                theme,
                motion,
                on_search_action,
            ));
        }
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
        let is_ws_active = !showing_search_results && effective_tab == TAB_WORKSPACE;
        general_items.push(render_nav_item(
            TAB_WORKSPACE,
            workspace_label,
            Some(IconSource::from(IconName::AppWindow)),
            tab_badge_override(TAB_WORKSPACE, None).as_deref(),
            is_ws_active,
            exiting,
            comp,
            motion,
            sink,
        ));
        if is_ws_active && search_results.is_none() && layout_mode.is_flat() {
            let sub_items: Vec<(SharedString, IconName, bool, WorkspaceSettingsCategory)> =
                WorkspaceSettingsCategory::SUB_CATEGORIES
                    .into_iter()
                    .map(|cat| {
                        (
                            i18n.msg_shared(cat.label_key()),
                            cat.icon(),
                            active_ws_cat == cat,
                            cat,
                        )
                    })
                    .collect();
            general_items.push(render_nav_sub_tree(
                "ws",
                &sub_items,
                &settings_search_ui.workspace_category,
                &settings_search_ui.content_scroll,
                active_highlight_target.is_some(),
                exiting,
                theme,
                motion,
                on_search_action,
            ));
        }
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

    for group in SettingsNavGroup::ALL {
        let visible_items: Vec<_> = plugin_buckets[usize::from(group.id())]
            .iter()
            .copied()
            .filter(|ptab| tab_visible(&ptab.id))
            .collect();
        let show_ai_mcp_fallback =
            group == SettingsNavGroup::AiAgents && !ai_plugin_registered && tab_visible(TAB_AI_MCP);
        if visible_items.is_empty() && !show_ai_mcp_fallback {
            continue;
        }
        let group_id = group.id();
        let contains_active = !showing_search_results
            && (visible_items.iter().any(|ptab| ptab.id == effective_tab)
                || (show_ai_mcp_fallback && effective_tab == TAB_AI_MCP));
        if contains_active {
            // Auto-uncollapse cleanly when navigating into a tab inside a collapsed group
            // so switching away later does not unexpectedly re-collapse it.
            settings_search_ui
                .collapsed_nav_groups
                .borrow_mut()
                .remove(&group_id);
        }
        let user_collapsed = settings_search_ui
            .collapsed_nav_groups
            .borrow()
            .contains(&group_id);
        let can_toggle_collapse = !exiting && !contains_active && search_results.is_none();
        let is_collapsed = user_collapsed && can_toggle_collapse;

        let collapsed_ref = Rc::clone(&settings_search_ui.collapsed_nav_groups);
        let chevron = if is_collapsed {
            IconName::ChevronRight
        } else {
            IconName::ChevronDown
        };
        let group_label = i18n.msg_shared(group.i18n_key());
        let toggle_a11y = SharedString::from(format!(
            "{}: {}",
            i18n.msg(if is_collapsed {
                AppSettingsKey::PrefsNavExpandGroup
            } else {
                AppSettingsKey::PrefsNavCollapseGroup
            }),
            group_label.as_ref()
        ));
        let hover_bg = theme.control_hover_bg;
        let muted = theme.text_muted;
        let radius_sm = comp.radius_sm;
        let group_header = with_hover_motion(
            ElementId::from(("settings-nav-group-hover", u64::from(group_id))),
            can_toggle_collapse,
            &motion,
            move |hover_t| {
                let mut hdr = div()
                    .id(ElementId::from((
                        "settings-nav-group-hdr",
                        u64::from(group_id),
                    )))
                    .w_full()
                    .px(ui_rem(6.0))
                    .pt(ui_rem(6.0))
                    .pb(ui_rem(3.0))
                    .rounded(ui_rem(radius_sm))
                    .bg(lerp_hsla(
                        hover_bg.alpha(0.0),
                        hover_bg,
                        if can_toggle_collapse { hover_t } else { 0.0 },
                    ))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(4.0));
                if can_toggle_collapse {
                    hdr = hdr
                        .role(gpui_kit::Role::Button)
                        .aria_label(toggle_a11y)
                        .cursor_pointer()
                        .on_click(move |_, window, _| {
                            let mut set = collapsed_ref.borrow_mut();
                            if !set.remove(&group_id) {
                                set.insert(group_id);
                            }
                            drop(set);
                            window.refresh();
                        });
                }
                hdr.child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(4.0))
                        .child(Icon::new(
                            chevron,
                            10.5,
                            muted.alpha(if can_toggle_collapse { 0.75 } else { 0.42 }),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(10.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(group_label),
                        ),
                )
            },
        );

        let mut section = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(ui_rem(2.0))
            .child(group_header);

        if !is_collapsed {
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
            if show_ai_mcp_fallback {
                section = section.child(render_nav_item(
                    TAB_AI_MCP,
                    i18n.msg_shared(AppSettingsKey::TabAiMcp),
                    Some(IconSource::from(IconName::Sparkles)),
                    tab_badge_override(TAB_AI_MCP, None).as_deref(),
                    !showing_search_results && effective_tab == TAB_AI_MCP,
                    exiting,
                    comp,
                    motion,
                    sink,
                ));
            }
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
    let is_about_active = !showing_search_results && effective_tab == TAB_ABOUT;
    let mut nav_footer = div()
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
                    is_about_active,
                    exiting,
                    comp,
                    motion,
                    sink,
                )),
        );
    if is_about_active && search_results.is_none() && layout_mode.is_flat() {
        let sub_items: Vec<(SharedString, IconName, bool, AboutSettingsCategory)> =
            AboutSettingsCategory::SUB_CATEGORIES
                .into_iter()
                .map(|cat| {
                    (
                        i18n.msg_shared(cat.label_key()),
                        cat.icon(),
                        active_about_cat == cat,
                        cat,
                    )
                })
                .collect();
        nav_footer = nav_footer.child(render_nav_sub_tree(
            "about",
            &sub_items,
            &settings_search_ui.about_category,
            &settings_search_ui.content_scroll,
            active_highlight_target.is_some(),
            exiting,
            theme,
            motion,
            on_search_action,
        ));
    }

    let left_rail_inner_bl =
        GroupRowPosition::inner_radius_for_scale(comp.radius_lg, vp_metrics.scale.factor(), 1.0);
    let left_rail = div()
        .id("settings-nav-rail")
        .role(gpui_kit::Role::Navigation)
        .aria_label(i18n.msg_shared(CoreKey::Preferences))
        .w(px(nav_w))
        .h_full()
        .flex_shrink_0()
        .rounded_bl(left_rail_inner_bl)
        .bg(theme.control_bg)
        .border_r_1()
        .border_color(if nav_a11y_focused {
            pawsh_components::resolve_focus_ring_color(comp, theme.control_bg)
        } else {
            theme.divider_hairline
        })
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(nav_scroll.smooth_scroll())
        .child(nav_footer);

    let faulted_plugins = view
        .plugin_descriptors
        .iter()
        .filter(|p| p.state == PluginState::Faulted)
        .count();
    let sub_menu_ctx = sub_menu::SubMenuOverviewContext {
        terminal_settings: view.terminal_settings,
        local_profiles,
        log_config,
        ui_settings,
        workspace_settings,
        window_settings,
        active_plugins,
        total_plugins: view.plugin_descriptors.len(),
        faulted_plugins,
        installed_external_plugins: plugins_ui.browser.installed.len(),
        update_snapshot,
        update_settings,
    };

    let render_tab_body = |slug: &str,
                           with_highlight: bool,
                           drilled_sub: Option<&SettingsSubSection>|
     -> AnyElement {
        let target_opt = if with_highlight {
            active_highlight_target
        } else {
            None
        };
        let scroll_opt = with_highlight.then_some(&settings_search_ui.content_scroll);
        let vp_opt = with_highlight.then_some(&settings_search_ui.content_viewport_bounds);
        let pending_opt = with_highlight.then_some(&settings_search_ui.pending_anchor_scroll);
        let search_cb_opt = with_highlight.then_some(on_search_action);
        match slug {
            TAB_TERMINAL => {
                let term_cat = match drilled_sub {
                    Some(SettingsSubSection::Terminal(c)) => *c,
                    _ => active_term_cat,
                };
                terminal_tab::render_terminal_tab_with_highlight(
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
                    term_cat,
                    target_opt,
                    scroll_opt,
                    vp_opt,
                    pending_opt,
                    search_cb_opt,
                )
            }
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
                let ws_cat = match drilled_sub {
                    Some(SettingsSubSection::Workspace(c)) => *c,
                    _ => active_ws_cat,
                };
                let all_tb_buttons =
                    crate::workbench::titlebar::all_titlebar_buttons(ui_extensions);
                workspace_tab::render_workspace_tab_with_highlight(
                    workspace_ui,
                    workspace_settings,
                    window_settings,
                    current_window_size,
                    ui_settings.locale,
                    ui_settings.window_close_behavior,
                    ui_settings.active_sessions_display,
                    ui_settings.resolved_ui_scale(),
                    ui_settings.ui_density,
                    ui_settings.settings_layout_mode,
                    &all_tb_buttons,
                    &ui_settings.hidden_titlebar_buttons,
                    ui_extensions.dockable_side_panels(),
                    &ui_settings.plugin_panel_docks,
                    i18n,
                    theme,
                    &motion,
                    on_workspace_action,
                    ws_cat,
                    target_opt,
                    scroll_opt,
                    vp_opt,
                    pending_opt,
                    search_cb_opt,
                )
            }
            TAB_AI_MCP => workspace_tab::render_mcp_server_fallback_tab(
                workspace_ui.mcp_server_enabled,
                i18n,
                theme,
                &motion,
                on_workspace_action,
                target_opt,
                scroll_opt,
                vp_opt,
                pending_opt,
                search_cb_opt,
            ),
            TAB_ABOUT | TAB_UPDATES => {
                let about_cat = match drilled_sub {
                    Some(SettingsSubSection::About(c)) => *c,
                    _ => active_about_cat,
                };
                // In Sub-menu mode, the Hero card lives on About Level 1 overview so drilled
                // sub-pages (`Updates & Release Notes`, `Backup & Reset`) don't duplicate it.
                let include_hero = drilled_sub.is_none();
                about_tab::render_about_tab_with_highlight(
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
                    about_cat,
                    include_hero,
                    target_opt,
                    scroll_opt,
                    vp_opt,
                    pending_opt,
                    search_cb_opt,
                )
            }
            TAB_PLUGINS => {
                let (show_mode_switch, forced_mode) = match drilled_sub {
                    Some(SettingsSubSection::Plugins(mode)) => (false, Some(*mode)),
                    _ => (true, None),
                };
                plugins_tab::render_plugins_tab_with_options(
                    plugins_ui,
                    view.plugin_descriptors,
                    i18n,
                    theme,
                    &motion,
                    sink,
                    on_plugins_action,
                    show_mode_switch,
                    forced_mode,
                )
            }
            other => {
                if let Some(SettingsSubSection::Plugin { tab_id, sub_id }) = drilled_sub
                    && tab_id.as_ref() == other
                    && let Some(sub_el) = ui_extensions.render_settings_sub_section(
                        tab_id.as_ref(),
                        sub_id.as_ref(),
                        view,
                        sink,
                    )
                {
                    sub_el
                } else {
                    ui_extensions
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
                        })
                }
            }
        }
    };

    let content_px = if vp_metrics.scale.to_design(modal_w) < 640.0 {
        16.0
    } else {
        22.0
    };
    let build_scroll_pane = |scroll_id: ElementId, slug: &str, primary: bool| {
        let (page_icon, group_label, page_title, page_desc) =
            resolve_settings_page_meta(slug, ui_extensions, view, i18n);
        let plugin_sub_sections =
            if tab_has_sub_menu(slug) || slug == TAB_KEYBINDINGS || slug == TAB_AI_MCP {
                Vec::new()
            } else {
                ui_extensions.settings_sub_sections(slug, view)
            };
        let has_sub_menu = tab_has_sub_menu(slug) || !plugin_sub_sections.is_empty();
        let drilled_sub = layout_mode
            .is_sub_menu()
            .then(|| settings_search_ui.active_sub_section_for_tab(slug))
            .flatten()
            .filter(|sub| match sub {
                SettingsSubSection::Plugin { sub_id, .. } => {
                    plugin_sub_sections.iter().any(|d| d.id == sub_id.as_ref())
                }
                _ => true,
            });
        let showing_sub_menu = layout_mode.is_sub_menu() && has_sub_menu && drilled_sub.is_none();

        let (display_icon, display_title, display_desc, top_nav_row) = if let Some(ref sub) =
            drilled_sub
        {
            let (sub_icon, sub_title, sub_desc) = match sub {
                SettingsSubSection::Plugin { sub_id, .. } => {
                    if let Some(desc) = plugin_sub_sections.iter().find(|d| d.id == sub_id.as_ref())
                    {
                        let icon = desc
                            .icon_path
                            .as_ref()
                            .map(|p| IconSource::from(p.clone()))
                            .or_else(|| page_icon.clone());
                        let title = sub_menu::resolve_plugin_sub_text(&desc.title, i18n);
                        let subtitle = (!desc.description.trim().is_empty())
                            .then(|| sub_menu::resolve_plugin_sub_text(&desc.description, i18n));
                        (icon, title, subtitle)
                    } else {
                        (page_icon, sub.title(i18n), None)
                    }
                }
                _ => (
                    Some(IconSource::from(sub.icon())),
                    sub.title(i18n),
                    Some(sub.description(i18n)),
                ),
            };
            let back_bar = sub_menu::render_sub_menu_back_bar(
                group_label,
                page_title,
                sub_title.clone(),
                &nav_cells,
                exiting || !primary,
                i18n,
                theme,
                motion,
                on_search_action,
            );
            (sub_icon, sub_title, sub_desc, back_bar)
        } else {
            let breadcrumb = div()
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(4.0))
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted.alpha(0.82))
                .child(group_label)
                .child(Icon::new(
                    IconName::ChevronRight,
                    10.0,
                    theme.text_muted.alpha(0.55),
                ))
                .child(
                    div()
                        .text_color(theme.text_muted)
                        .font_weight(FontWeight::MEDIUM)
                        .whitespace_nowrap()
                        .truncate()
                        .child(page_title.clone()),
                )
                .into_any_element();
            (page_icon, page_title, page_desc, breadcrumb)
        };

        let mut title_row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .items_center()
            .gap(ui_rem(8.0));
        if let Some(ic) = display_icon {
            title_row = title_row.child(Icon::new(ic, 16.0, theme.accent));
        }
        title_row = title_row.child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .whitespace_nowrap()
                .truncate()
                .child(display_title),
        );

        let mut header_inner = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .max_w(ui_rem(SETTINGS_CONTENT_MAX_WIDTH))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(ui_rem(3.0))
            .child(top_nav_row)
            .child(title_row);

        if let Some(desc) = display_desc {
            header_inner = header_inner.child(
                div()
                    .w_full()
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(desc),
            );
        }

        // Focused in-page category sub-tab pills for multi-section core tabs (Flat mode only;
        // Sub-menu mode uses macOS-style drill-down navigation instead).
        if primary && layout_mode.is_flat() {
            let category_strip: Option<AnyElement> = match slug {
                TAB_TERMINAL => Some(render_category_pill_bar(
                    "term",
                    &TerminalSettingsCategory::ALL
                        .into_iter()
                        .map(|c| (c, i18n.msg_shared(c.label_key()), c.icon()))
                        .collect::<Vec<_>>(),
                    active_term_cat,
                    &settings_search_ui.terminal_category,
                    &settings_search_ui.content_scroll,
                    active_highlight_target.is_some(),
                    comp,
                    motion,
                    on_search_action,
                )),
                TAB_WORKSPACE => Some(render_category_pill_bar(
                    "ws",
                    &WorkspaceSettingsCategory::ALL
                        .into_iter()
                        .map(|c| (c, i18n.msg_shared(c.label_key()), c.icon()))
                        .collect::<Vec<_>>(),
                    active_ws_cat,
                    &settings_search_ui.workspace_category,
                    &settings_search_ui.content_scroll,
                    active_highlight_target.is_some(),
                    comp,
                    motion,
                    on_search_action,
                )),
                TAB_ABOUT | TAB_UPDATES => Some(render_category_pill_bar(
                    "about",
                    &AboutSettingsCategory::ALL
                        .into_iter()
                        .map(|c| (c, i18n.msg_shared(c.label_key()), c.icon()))
                        .collect::<Vec<_>>(),
                    active_about_cat,
                    &settings_search_ui.about_category,
                    &settings_search_ui.content_scroll,
                    active_highlight_target.is_some(),
                    comp,
                    motion,
                    on_search_action,
                )),
                _ => None,
            };
            if let Some(strip) = category_strip {
                header_inner = header_inner.child(div().w_full().pt(ui_rem(6.0)).child(strip));
            }
        }

        let pinned_page_header = div()
            .w_full()
            .flex_shrink_0()
            .px(ui_rem(content_px))
            .pt(ui_rem(dm.settings_content_py.min(14.0)))
            .pb(ui_rem(dm.settings_page_hdr_pb + 2.0))
            .border_b_1()
            .border_color(theme.divider_hairline)
            .child(header_inner);

        let context_banner = primary
            .then_some(search_results.as_ref())
            .flatten()
            .map(|res| {
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(ui_rem(content_px))
                    .pt(ui_rem(10.0))
                    .child(
                        div()
                            .w_full()
                            .max_w(ui_rem(SETTINGS_CONTENT_MAX_WIDTH))
                            .mx_auto()
                            .child(search::render_search_context_banner(
                                slug,
                                res,
                                settings_search_ui.highlighted_target.as_ref(),
                                i18n,
                                theme,
                                &motion,
                                on_search_action,
                            )),
                    )
            });

        // Tabs with their own internal virtualized list (`uniform_list` / `list`) own
        // scrolling natively so we bypass the outer `overflow_y_scroll()` to avoid double-scroll.
        // In Sub-menu overview mode, `Plugins` renders its lightweight macOS drill-down menu inside
        // the outer scroll pane instead of mounting the virtualized list.
        let uses_native_vlist =
            slug == TAB_KEYBINDINGS || (slug == TAB_PLUGINS && !showing_sub_menu);
        let body_content = if showing_sub_menu {
            if plugin_sub_sections.is_empty() {
                let target_opt = if primary {
                    active_highlight_target
                } else {
                    None
                };
                let scroll_opt = primary.then_some(&settings_search_ui.content_scroll);
                let vp_opt = primary.then_some(&settings_search_ui.content_viewport_bounds);
                let pending_opt = primary.then_some(&settings_search_ui.pending_anchor_scroll);
                sub_menu::render_sub_menu_overview(
                    slug,
                    &sub_menu_ctx,
                    &nav_cells,
                    primary && active_highlight_target.is_some(),
                    exiting || !primary,
                    i18n,
                    theme,
                    motion,
                    on_search_action,
                    on_plugins_action,
                    on_update_action,
                    target_opt,
                    scroll_opt,
                    vp_opt,
                    pending_opt,
                )
            } else {
                let overview_header =
                    ui_extensions.render_settings_overview_header(slug, view, sink);
                sub_menu::render_plugin_sub_menu_overview(
                    slug,
                    &plugin_sub_sections,
                    overview_header,
                    &nav_cells,
                    primary && active_highlight_target.is_some(),
                    exiting || !primary,
                    i18n,
                    theme,
                    motion,
                    on_search_action,
                )
            }
        } else {
            render_tab_body(slug, primary, drilled_sub.as_ref())
        };
        let body_area: AnyElement = if uses_native_vlist {
            div()
                .flex_1()
                .min_h(px(0.0))
                .min_w(ui_rem(0.0))
                .w_full()
                .overflow_hidden()
                .px(ui_rem(content_px))
                .pt(ui_rem(12.0))
                .pb(ui_rem(10.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_1()
                        .min_h(px(0.0))
                        .min_w(ui_rem(0.0))
                        .w_full()
                        .max_w(ui_rem(SETTINGS_CONTENT_MAX_WIDTH))
                        .mx_auto()
                        .flex()
                        .flex_col()
                        .child(body_content),
                )
                .into_any_element()
        } else {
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
                .flex_1()
                .min_h(px(0.0))
                .min_w(ui_rem(0.0))
                .w_full()
                .overflow_y_scroll()
                .px(ui_rem(content_px))
                .pt(ui_rem(14.0))
                .pb(ui_rem(dm.settings_content_py + 8.0))
                .children(vp_probe)
                .child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .max_w(ui_rem(SETTINGS_CONTENT_MAX_WIDTH))
                        .mx_auto()
                        .child(body_content),
                );

            if primary {
                scroll_div
                    .smooth_scroll_with(&settings_search_ui.content_scroll)
                    .into_any_element()
            } else {
                scroll_div.smooth_scroll().into_any_element()
            }
        };

        div()
            .size_full()
            .min_h(px(0.0))
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(pinned_page_header)
            .children(context_banner)
            .child(body_area)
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

    let content_a11y_focused = settings_focus == Some(A11Y_NODE_SETTINGS_CONTENT);
    let mut modal_card = div()
        .id("pawsh-settings-panel")
        .role(gpui_kit::Role::Dialog)
        .aria_label(i18n.msg_shared(CoreKey::Preferences))
        .relative()
        .w(px(modal_w))
        .h(px(modal_h))
        .rounded(ui_rem(comp.radius_lg))
        .when(!comp.acrylic_blur, |d| d.bg(theme.modal_bg))
        .border_1()
        .border_color(if content_a11y_focused {
            pawsh_components::resolve_focus_ring_color(comp, theme.modal_bg)
        } else {
            theme.overlay_border
        })
        .shadow(comp.modal_shadow(&motion))
        .overflow_hidden()
        .flex()
        .flex_col()
        .text_color(theme.text)
        .child(
            AcrylicBackdrop::new(AcrylicSurfaceKind::FloatingModal, theme.modal_bg, comp)
                .radius(comp.radius_lg)
                .quality_tier(BackdropQualityTier::from_policy(
                    &motion,
                    theme.palette.high_contrast,
                )),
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
        let blur_history_exclude = terminal_ui.history_exclude_focused;
        let blur_log_dir = terminal_ui.log_dir_focused;
        let blur_working_dir = terminal_ui.working_dir_focused;
        let blur_ws_width = workspace_ui.width_focused;
        let blur_ws_height = workspace_ui.height_focused;
        let blur_plugins_search =
            plugins_ui.search_focused || plugins_ui.browser.has_focused_input();
        let cb_search_blur = on_search_action.clone();
        let cb_blur = on_terminal_action.clone();
        let cb_ws_blur = on_workspace_action.clone();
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
                if blur_ws_width {
                    cb_ws_blur(
                        CoreWorkspaceAction::SetStartupWidthInputFocus(false),
                        window,
                        cx,
                    );
                }
                if blur_ws_height {
                    cb_ws_blur(
                        CoreWorkspaceAction::SetStartupHeightInputFocus(false),
                        window,
                        cx,
                    );
                }
                if blur_plugins_search {
                    cb_plugins_blur(CorePluginsAction::BlurSearch, window, cx);
                }
                if (blur_font_features
                    || blur_bell_path
                    || blur_term_input
                    || blur_word_separators
                    || blur_history_exclude)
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
                    if blur_history_exclude {
                        (handler.0)(
                            TerminalAdvancedAction::SetHistoryExcludeInputFocus(false),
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
pub use render_core_settings_modal as render_core_settings_drawer;

fn resolve_settings_page_meta(
    slug: &str,
    ui_extensions: &UiExtensionRegistry,
    view: &WorkspaceRenderView<'_>,
    i18n: &pawsh_core::I18nSnapshot,
) -> (
    Option<IconSource>,
    SharedString,
    SharedString,
    Option<SharedString>,
) {
    match slug {
        TAB_TERMINAL => (
            Some(IconSource::from(IconName::Terminal)),
            i18n.msg_shared(AppSettingsKey::PrefsGroupGeneral),
            i18n.msg_shared(CoreKey::TabTerminal),
            Some(i18n.msg_shared(AppSettingsKey::TabDescTerminal)),
        ),
        TAB_KEYBINDINGS => (
            Some(IconSource::from(IconName::Command)),
            i18n.msg_shared(AppSettingsKey::PrefsGroupGeneral),
            i18n.msg_shared(AppSettingsKey::TabKeybindings),
            Some(i18n.msg_shared(AppSettingsKey::TabDescKeybindings)),
        ),
        TAB_WORKSPACE => (
            Some(IconSource::from(IconName::AppWindow)),
            i18n.msg_shared(AppSettingsKey::PrefsGroupGeneral),
            i18n.msg_shared(AppSettingsKey::TabWorkspace),
            Some(i18n.msg_shared(AppSettingsKey::TabDescWorkspace)),
        ),
        TAB_AI_MCP => (
            Some(IconSource::from(IconName::Sparkles)),
            i18n.msg_shared(AppSettingsKey::PrefsGroupAiAgents),
            i18n.msg_shared(AppSettingsKey::TabAiMcp),
            Some(i18n.msg_shared(AppSettingsKey::TabDescAiMcp)),
        ),
        TAB_PLUGINS => (
            Some(IconSource::from(IconName::Puzzle)),
            i18n.msg_shared(CoreKey::Preferences),
            i18n.msg_shared(CoreKey::TabPlugins),
            Some(i18n.msg_shared(AppSettingsKey::TabDescPlugins)),
        ),
        TAB_ABOUT | TAB_UPDATES => (
            Some(IconSource::from(IconName::Pawsh)),
            i18n.msg_shared(CoreKey::Preferences),
            i18n.msg_shared(AppSettingsKey::TabAbout),
            Some(i18n.msg_shared(AppSettingsKey::TabDescAbout)),
        ),
        other => ui_extensions
            .settings_tabs()
            .iter()
            .find(|t| t.id == other)
            .map_or_else(
                || {
                    (
                        Some(IconSource::from(IconName::Puzzle)),
                        i18n.msg_shared(AppSettingsKey::PrefsGroupExtensions),
                        SharedString::new(other),
                        None,
                    )
                },
                |t| {
                    let grp = classify_settings_tab_group(t);
                    let desc = ui_extensions
                        .settings_tab_description(other, view)
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| sub_menu::resolve_plugin_sub_text(&s, i18n));
                    (
                        t.icon_path.as_ref().map(|p| IconSource::from(p.clone())),
                        i18n.msg_shared(grp.i18n_key()),
                        i18n.resolve_settings_tab_label(t),
                        desc,
                    )
                },
            ),
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "generic sub-tree helper renders indented left-rail links for multi-section core tabs"
)]
fn render_nav_sub_tree<T: Copy + Eq + 'static>(
    prefix: &'static str,
    items: &[(SharedString, IconName, bool, T)],
    category_cell: &Rc<Cell<T>>,
    content_scroll: &gpui_kit::ScrollHandle,
    has_highlight: bool,
    disabled: bool,
    theme: &pawsh_ui::ResolvedTheme,
    motion: pawsh_motion::MotionPolicy,
    on_search_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let mut tree = div()
        .w_full()
        .pl(ui_rem(14.0))
        .ml(ui_rem(8.0))
        .border_l_1()
        .border_color(theme.divider_hairline)
        .flex()
        .flex_col()
        .gap(ui_rem(1.5))
        .py(ui_rem(2.0));

    let radius_sm = theme.components.radius_sm;
    for (idx, (label, icon, active, cat_val)) in items.iter().enumerate() {
        let cell = Rc::clone(category_cell);
        let scroll = content_scroll.clone();
        let search_cb = Rc::clone(on_search_action);
        let cat = *cat_val;
        let base_bg = if *active {
            theme.accent_subtle_bg
        } else {
            theme.control_bg.alpha(0.0)
        };
        let hover_bg = if *active {
            theme.accent_subtle_bg
        } else {
            theme.control_hover_bg
        };
        let fg = if *active {
            theme.accent
        } else {
            theme.text_muted
        };
        let ic_name = *icon;
        let label_owned = label.clone();
        let weight = if *active {
            FontWeight::MEDIUM
        } else {
            FontWeight::NORMAL
        };

        let row = with_hover_motion(
            ElementId::from((
                "settings-sub-nav-hover",
                settings_tab_id_hash(prefix) ^ (idx as u64),
            )),
            !disabled,
            &motion,
            move |hover_t| {
                div()
                    .id(ElementId::from((
                        "settings-sub-nav",
                        settings_tab_id_hash(prefix) ^ (idx as u64),
                    )))
                    .w_full()
                    .h(ui_rem(24.0))
                    .px(ui_rem(8.0))
                    .rounded(ui_rem(radius_sm))
                    .bg(lerp_hsla(base_bg, hover_bg, hover_t))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .when(!disabled, |d| {
                        d.on_click(move |_, window, cx| {
                            cell.set(cat);
                            scroll.set_offset(point(px(0.0), px(0.0)));
                            if has_highlight {
                                search_cb(CoreSettingsSearchAction::ClearHighlight, window, cx);
                            }
                            window.refresh();
                        })
                    })
                    .child(Icon::new(ic_name, ICON_SM - 1.5, fg))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(11.0))
                            .font_weight(weight)
                            .text_color(fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label_owned),
                    )
            },
        );
        tree = tree.child(row);
    }

    tree.into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "generic category pill bar renders focused in-page sub-tabs for multi-section core tabs"
)]
fn render_category_pill_bar<T: Copy + Eq + 'static>(
    prefix: &'static str,
    categories: &[(T, SharedString, IconName)],
    active: T,
    category_cell: &Rc<Cell<T>>,
    content_scroll: &gpui_kit::ScrollHandle,
    has_highlight: bool,
    comp: &pawsh_components::ComponentTheme,
    motion: pawsh_motion::MotionPolicy,
    on_search_action: &CoreSettingsSearchCallback,
) -> AnyElement {
    let mut bar = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));

    for (idx, (cat_val, label, icon)) in categories.iter().enumerate() {
        let cell = Rc::clone(category_cell);
        let scroll = content_scroll.clone();
        let search_cb = Rc::clone(on_search_action);
        let cat = *cat_val;
        bar = bar.child(
            Chip::new(
                ElementId::from((
                    "settings-cat-pill",
                    settings_tab_id_hash(prefix) ^ (idx as u64),
                )),
                label.clone(),
                comp,
            )
            .icon(*icon)
            .active(*cat_val == active)
            .bordered(true)
            .tone(Tone::Accent)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                cell.set(cat);
                scroll.set_offset(point(px(0.0), px(0.0)));
                if has_highlight {
                    search_cb(CoreSettingsSearchAction::ClearHighlight, window, cx);
                }
                window.refresh();
            }),
        );
    }

    bar.into_any_element()
}

pub(crate) fn resolve_about_nav_badge(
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
            classify_settings_tab_group(&sample_tab("ai", 70)),
            SettingsNavGroup::AiAgents
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("intellisense", 45)),
            SettingsNavGroup::TerminalTools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("search", 64)),
            SettingsNavGroup::TerminalTools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("recorder", 62)),
            SettingsNavGroup::TerminalTools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("mux", 59)),
            SettingsNavGroup::TerminalTools
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("tabs", 42)),
            SettingsNavGroup::Workflow
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("notifications", 68)),
            SettingsNavGroup::Workflow
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("cloud_sync", 68)),
            SettingsNavGroup::Workflow
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("shortcuts_hud", 46)),
            SettingsNavGroup::Workflow
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("triggers", 60)),
            SettingsNavGroup::Workflow
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("ssh", 50)),
            SettingsNavGroup::SshTransfers
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("env_isolation", 45)),
            SettingsNavGroup::ProtocolsSecurity
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("serial", 55)),
            SettingsNavGroup::ProtocolsSecurity
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("telnet", 56)),
            SettingsNavGroup::ProtocolsSecurity
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("containers", 57)),
            SettingsNavGroup::ProtocolsSecurity
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("mosh", 58)),
            SettingsNavGroup::ProtocolsSecurity
        );
        assert_eq!(
            classify_settings_tab_group(&sample_tab("third_party_tool", 80)),
            SettingsNavGroup::Extensions
        );
    }

    #[test]
    fn resolve_active_settings_tab_routes_about_updates_and_ai_mcp_fallback() {
        let ui_ext = UiExtensionRegistry::new();
        assert_eq!(resolve_active_settings_tab(TAB_ABOUT, &ui_ext), TAB_ABOUT);
        assert_eq!(resolve_active_settings_tab(TAB_UPDATES, &ui_ext), TAB_ABOUT);
        assert_eq!(resolve_active_settings_tab(TAB_AI_MCP, &ui_ext), TAB_AI_MCP);
        assert!(ordered_settings_tabs(&ui_ext).contains(&TAB_AI_MCP));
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

    #[test]
    fn visual_nav_groups_split_crowded_buckets_cleanly() {
        let all_known = [
            ("themes", 10, SettingsNavGroup::Appearance),
            ("colors", 20, SettingsNavGroup::Appearance),
            ("acrylic", 30, SettingsNavGroup::Appearance),
            ("motion", 35, SettingsNavGroup::Appearance),
            ("minimap", 44, SettingsNavGroup::Appearance),
            ("ai", 70, SettingsNavGroup::AiAgents),
            ("highlighter", 40, SettingsNavGroup::TerminalTools),
            ("intellisense", 45, SettingsNavGroup::TerminalTools),
            ("command_blocks", 46, SettingsNavGroup::TerminalTools),
            ("telemetry", 47, SettingsNavGroup::TerminalTools),
            ("search", 64, SettingsNavGroup::TerminalTools),
            ("recorder", 62, SettingsNavGroup::TerminalTools),
            ("mux", 59, SettingsNavGroup::TerminalTools),
            ("tabs", 42, SettingsNavGroup::Workflow),
            ("notifications", 68, SettingsNavGroup::Workflow),
            ("quick_launch", 48, SettingsNavGroup::Workflow),
            ("history_panel", 49, SettingsNavGroup::Workflow),
            ("cloud_sync", 68, SettingsNavGroup::Workflow),
            ("shortcuts_hud", 46, SettingsNavGroup::Workflow),
            ("triggers", 60, SettingsNavGroup::Workflow),
            ("ssh", 50, SettingsNavGroup::SshTransfers),
            ("ssh_tunnels", 51, SettingsNavGroup::SshTransfers),
            ("scp", 52, SettingsNavGroup::SshTransfers),
            ("sftp", 53, SettingsNavGroup::SshTransfers),
            ("env_isolation", 45, SettingsNavGroup::ProtocolsSecurity),
            ("serial", 55, SettingsNavGroup::ProtocolsSecurity),
            ("telnet", 56, SettingsNavGroup::ProtocolsSecurity),
            ("containers", 57, SettingsNavGroup::ProtocolsSecurity),
            ("mosh", 58, SettingsNavGroup::ProtocolsSecurity),
            ("vnc", 60, SettingsNavGroup::ProtocolsSecurity),
            ("rdp", 61, SettingsNavGroup::ProtocolsSecurity),
            ("third_party_tool", 80, SettingsNavGroup::Extensions),
        ];

        let mut counts = [0usize; 7];
        for (id, prio, expected) in all_known {
            let grp = classify_settings_tab_group(&sample_tab(id, prio));
            assert_eq!(grp, expected, "unexpected nav group for tab `{id}`");
            counts[usize::from(grp.id())] += 1;
        }
        // Every visual group stays concise (<= 7 items) for rapid scanning.
        for (idx, count) in counts.iter().enumerate() {
            assert!(
                *count <= 7,
                "visual nav group #{idx} has {count} items (> 7)"
            );
        }
    }

    #[test]
    fn core_tab_sub_categories_cover_every_anchor() {
        let term_anchors = [
            ("profiles", TerminalSettingsCategory::General),
            ("working_dir", TerminalSettingsCategory::General),
            ("shell_integration", TerminalSettingsCategory::General),
            ("fonts", TerminalSettingsCategory::Display),
            ("typography", TerminalSettingsCategory::Display),
            ("cursor", TerminalSettingsCategory::Display),
            ("output_display", TerminalSettingsCategory::Display),
            ("keyboard", TerminalSettingsCategory::Input),
            ("clipboard", TerminalSettingsCategory::Input),
            ("paste_safety", TerminalSettingsCategory::Input),
            ("audio_bell", TerminalSettingsCategory::Input),
            ("scrollback", TerminalSettingsCategory::History),
            ("history", TerminalSettingsCategory::History),
            ("emulation", TerminalSettingsCategory::History),
            ("window_title", TerminalSettingsCategory::System),
            ("logging", TerminalSettingsCategory::System),
            ("oobe", TerminalSettingsCategory::System),
        ];
        for (anchor, expected) in term_anchors {
            assert_eq!(TerminalSettingsCategory::for_anchor(anchor), expected);
            assert!(TerminalSettingsCategory::All.includes_anchor(anchor));
            assert!(expected.includes_anchor(anchor));
        }

        let ws_anchors = [
            ("language", WorkspaceSettingsCategory::Interface),
            ("ui_scale", WorkspaceSettingsCategory::Interface),
            ("titlebar_buttons", WorkspaceSettingsCategory::Interface),
            ("panel_positions", WorkspaceSettingsCategory::Interface),
            ("workspace_restore", WorkspaceSettingsCategory::Window),
            ("startup_size", WorkspaceSettingsCategory::Window),
            ("window_modes", WorkspaceSettingsCategory::Window),
            ("quake_visor", WorkspaceSettingsCategory::Quake),
            ("quake_layout", WorkspaceSettingsCategory::Quake),
        ];
        for (anchor, expected) in ws_anchors {
            assert_eq!(WorkspaceSettingsCategory::for_anchor(anchor), expected);
            assert!(WorkspaceSettingsCategory::All.includes_anchor(anchor));
            assert!(expected.includes_anchor(anchor));
        }

        let about_anchors = [
            ("hero", AboutSettingsCategory::Updates),
            ("release_notes", AboutSettingsCategory::Updates),
            ("update_prefs", AboutSettingsCategory::Updates),
            ("settings_management", AboutSettingsCategory::Backup),
            ("build_info", AboutSettingsCategory::Info),
            ("links", AboutSettingsCategory::Info),
        ];
        for (anchor, expected) in about_anchors {
            assert_eq!(AboutSettingsCategory::for_anchor(anchor), expected);
            assert!(AboutSettingsCategory::All.includes_anchor(anchor));
            assert!(expected.includes_anchor(anchor));
        }
    }
}
