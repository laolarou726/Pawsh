//! Minimal 38px Core frameless titlebar with plugin anchor slots (`TitlebarSlot::Left` /
//! `TitlebarSlot::Right`), zero-alloc tuple `ElementId` tab pills, and preserved
//! cross-platform window controls and brand emblem (`IconName::Pawsh`).

use crate::i18n::{AppSettingsKey, WorkbenchKey};
use crate::workbench::state::PopoverWorkingDirSelection;
use gpui_kit::{
    AnyElement, AppContext, Context, DragMoveEvent, ElementId, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, canvas, div, px, rgba,
};
use pawsh_components::{
    ButtonVariant, Chip, ControlSize, Divider, Icon, IconButton, IconSource, Popover, TabPill,
    Tone, TooltipView,
};
use pawsh_config::{
    RecentWorkspacesState, WorkspaceFolderEntry, normalize_workspace_folder_path,
    workspace_folder_comparison_key,
};
use pawsh_core::{ConnectionState, LOCAL_TRANSPORT_ID, PluginId, TabId};
use pawsh_motion::{
    MotionChannel, MotionTokens, PopoverEdge, PresencePhase, SmoothScrollExt, SpringPreset,
    lerp_hsla, with_hover_motion, with_motion_value,
};
use pawsh_plugin_api::{
    CommandId, HostAction, OverlayId, TabDragPayload, TabDragVisualMode, TabDropIndicator,
    TabOrganizationProvider, TabSlotRect, TerminalProgressState, TerminalProgressUpdate,
    TitlebarSlot, WorkspaceHub,
};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use pawsh_ui::theme_runtime::{
    GlassTokens, ResolvedTheme, resolve_color_tag, rgb_to_hsla, status_dot_color,
};
use pawsh_ui::ui_rem;
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{TITLEBAR_HEIGHT, handle_titlebar_drag_mouse_down};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, TabSummary, UiExtensionRegistry,
    WorkspaceRenderView,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Canonical embedded vector icon for a discovered local terminal profile kind.
pub const fn local_profile_icon(kind: LocalProfileKind) -> IconName {
    match kind {
        LocalProfileKind::PowerShell => IconName::SquareTerminal,
        LocalProfileKind::Wsl => IconName::Cpu,
        LocalProfileKind::VisualStudio => IconName::Code,
        LocalProfileKind::Conda => IconName::Package,
        LocalProfileKind::GitBash => IconName::GitBranch,
        LocalProfileKind::CommandPrompt
        | LocalProfileKind::UnixShell
        | LocalProfileKind::Custom => IconName::Terminal,
    }
}

/// Popover ID for Core's local terminal profile switcher dropdown.
pub const CORE_POPOVER_LOCAL_PROFILES: &str = "pawsh.core.local_profiles";

/// Core command ID opening the native OS folder picker to launch a local workspace tab.
pub const CORE_CMD_OPEN_FOLDER: &str = "core.open_folder";

/// Core command ID opening the native OS folder picker to launch a local split pane.
pub const CORE_CMD_OPEN_FOLDER_SPLIT: &str = "core.open_folder_split";

/// Core command ID opening a new local tab rooted in the active local tab's working folder.
pub const CORE_CMD_NEW_TAB_IN_CURRENT_FOLDER: &str = "core.new_tab_in_current_folder";

/// Popover command ID resetting the target working folder to Default.
pub const CORE_CMD_POPOVER_CWD_DEFAULT: &str = "core.popover.cwd_default";

/// Popover command ID targeting the active local tab's current working folder.
pub const CORE_CMD_POPOVER_CWD_CURRENT: &str = "core.popover.cwd_current";

/// Popover command ID opening the native OS folder picker to select a target working folder.
pub const CORE_CMD_POPOVER_CWD_BROWSE: &str = "core.popover.cwd_browse";

/// Popover command prefix targeting a specific local folder path (`core.popover.cwd_set:<path>`).
pub const CORE_CMD_POPOVER_CWD_SET_PREFIX: &str = "core.popover.cwd_set:";

/// Popover command prefix launching a local profile by index using the active working-folder selection.
pub const CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX: &str = "core.popover.launch_profile:";

/// Popover command prefix splitting a local profile by index using the active working-folder selection.
pub const CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX: &str = "core.popover.split_profile:";

/// Popover command prefix opening the native OS folder picker for a specific local profile index.
pub const CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX: &str = "core.popover.pick_folder_profile:";

/// Command prefix opening a saved workspace folder in a new local tab (`core.workspace.open_folder:<path>`).
pub const CORE_CMD_WORKSPACE_OPEN_PREFIX: &str = "core.workspace.open_folder:";

/// Command prefix opening a saved workspace folder in a horizontal split pane (`core.workspace.split_folder:<path>`).
pub const CORE_CMD_WORKSPACE_SPLIT_PREFIX: &str = "core.workspace.split_folder:";

/// Command prefix toggling the pinned/starred state of a saved workspace folder (`core.workspace.toggle_pin:<path>`).
pub const CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX: &str = "core.workspace.toggle_pin:";

/// Optional compact update status pill rendered in the titlebar right toolbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TitlebarUpdateBadge {
    pub label: String,
    pub ready_to_install: bool,
    pub downloading: bool,
}

/// Returns `true` when the top titlebar tab strip should be rendered.
///
/// Honors `view.active_sessions_display`, while keeping a Core safety fallback when configured
/// for `LeftList` without any active left session sidebar (`pawsh.ssh` or `pawsh.tabs`) so
/// Pure Core mode never strands users without tab switching.
pub fn should_show_top_tabs(
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &UiExtensionRegistry,
) -> bool {
    if view.chrome_layout.hide_sidebars {
        return true;
    }
    if view.active_sessions_display.shows_top_tabs() {
        return true;
    }
    let has_left_session_sidebar = ui_extensions.is_active(&PluginId::from("pawsh.ssh"))
        || ui_extensions.is_active(&PluginId::from("pawsh.tabs"));
    !has_left_session_sidebar
}

/// Renders Core's minimal 38px titlebar.
///
/// When all plugins are disabled, ONLY platform insets, the Core tab strip, `+` New Local
/// Tab, drag spacer, New Window, Always on Top, Core `⚙` Preferences button, and native
/// platform window controls appear.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI titlebar renderer threads workspace view, window flags, progress map, and sink"
)]
pub fn render_core_titlebar<S: std::hash::BuildHasher>(
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &mut UiExtensionRegistry,
    window: &Window,
    local_profiles_open: bool,
    window_maximized: bool,
    always_on_top: bool,
    quake_visor_active: bool,
    tab_progress: &HashMap<TabId, TerminalProgressUpdate, S>,
    update_badge: Option<&TitlebarUpdateBadge>,
    sink: &HostActionSink,
) -> AnyElement {
    render_core_titlebar_with_drag(
        view,
        ui_extensions,
        window,
        local_profiles_open,
        window_maximized,
        always_on_top,
        quake_visor_active,
        tab_progress,
        update_badge,
        None,
        sink,
    )
}

/// Renders Core's 38px titlebar with Core-mode tab drag insertion indicator support.
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI titlebar renderer threads workspace view, window flags, drag indicator, and sink"
)]
pub fn render_core_titlebar_with_drag<S: std::hash::BuildHasher>(
    view: &WorkspaceRenderView<'_>,
    ui_extensions: &mut UiExtensionRegistry,
    window: &Window,
    local_profiles_open: bool,
    window_maximized: bool,
    always_on_top: bool,
    quake_visor_active: bool,
    tab_progress: &HashMap<TabId, TerminalProgressUpdate, S>,
    update_badge: Option<&TitlebarUpdateBadge>,
    core_drag_indicator: Option<TabDropIndicator>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);
    let chrome = view.chrome_layout;
    let bar_h = if chrome.show_tab_bar {
        chrome.titlebar_height()
    } else {
        TITLEBAR_HEIGHT
    };
    let compact = chrome.compact_bars;
    let ctrl_h = if compact { 22.0 } else { 26.0 };
    let bar_bottom = chrome.titlebar_at_bottom();
    let env_style = view
        .active_env_style
        .map(pawsh_core::EnvironmentVisualStyle::clamped);
    let divider_color = env_style
        .as_ref()
        .and_then(|s| s.border_color)
        .map_or(glass.divider, |rgb| rgb_to_hsla(rgb, 0.45));

    let mut bar = div()
        .id("pawsh-titlebar")
        .h(ui_rem(bar_h))
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .bg(glass.titlebar_bg)
        .border_color(divider_color)
        .relative()
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            handle_titlebar_drag_mouse_down(ev, window);
        })
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            glass.titlebar_bg,
            &theme.components,
        ));
    bar = if bar_bottom {
        bar.border_t_1()
    } else {
        bar.border_b_1()
    };

    // Optional Visual Environment Isolation top-bar color wash (non-interactive; preserves drag areas!).
    if let Some(env) = &env_style
        && let Some(tint_rgb) = env.titlebar_tint
        && env.titlebar_tint_alpha > 0.001
    {
        bar = bar.child(
            div()
                .absolute()
                .inset_0()
                .bg(rgb_to_hsla(tint_rgb, env.titlebar_tint_alpha)),
        );
    }

    // 1. Platform-specific left inset (macOS 78px traffic lights vs Win/Linux 36px Pawsh brand mark)
    let compact_left_inset = (cfg!(target_os = "macos") && bar_bottom)
        || (!cfg!(target_os = "macos") && chrome.hide_window_controls);
    bar = bar.child(render_left_platform_inset(theme, compact_left_inset));

    // 2. Left plugin slot (e.g. Sidebar toggle from `pawsh.ssh`) — omitted when empty or hidden in Quake mode!
    let left_items = if chrome.hide_toolbar_actions {
        Vec::new()
    } else {
        ui_extensions.render_titlebar_slot(TitlebarSlot::Left, view, sink)
    };
    if !left_items.is_empty() {
        let mut left_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });
        for item in left_items {
            left_group = left_group.child(item);
        }
        bar = bar.child(left_group).child(
            div()
                .h_full()
                .px(px(6.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
        );
    }

    // 3. Scrollable Tab Strip — always lets active tab-strip plugins (e.g. `pawsh.tabs`) sync
    // workspace tab metadata for left-sidebar grouping/context menus, and mounts the top strip
    // only when `should_show_top_tabs` is enabled.
    let show_top_tabs = should_show_top_tabs(view, ui_extensions);
    let plugin_strip = ui_extensions.render_tab_strip(view, window, sink);
    if show_top_tabs {
        if let Some(plugin_strip) = plugin_strip {
            bar = bar.child(plugin_strip);
        } else {
            let slot_rects: Rc<RefCell<Vec<TabSlotRect>>> =
                Rc::new(RefCell::new(Vec::with_capacity(view.tabs.len())));
            let hub_for_slots = view
                .services
                .get::<Arc<dyn WorkspaceHub>>()
                .map(|outer| Arc::clone(&*outer));
            let window_id = view.window_id;
            let ordered_ids: Vec<TabId> = view.tabs.iter().map(|t| t.id).collect();
            let strip_drop_sink = sink.clone();
            let mut tab_strip = div()
                .id("pawsh-tab-strip")
                .min_w(px(0.0))
                .flex_shrink(1.0)
                .flex()
                .flex_row()
                .items_center()
                .gap(px(3.0))
                .h_full()
                .py(px(if compact { 3.0 } else { 5.0 }))
                .overflow_x_scroll()
                .can_drop(|value, _, _| value.is::<TabDragPayload>())
                .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                    strip_drop_sink(
                        HostAction::InvokeCommand(CommandId::new(
                            "core.tabs.core_drag_indicator:none",
                        )),
                        window,
                        cx,
                    );
                    if let TabDragPayload::Tab {
                        source_window_id,
                        tab_id,
                        ..
                    } = payload
                    {
                        if *source_window_id != window_id {
                            strip_drop_sink(
                                HostAction::InvokeCommand(CommandId::new(format!(
                                    "core.tabs.adopt:{source_window_id}:{tab_id}:none:1"
                                ))),
                                window,
                                cx,
                            );
                        } else if let Some(next_order) = move_tab_to_end(&ordered_ids, *tab_id) {
                            strip_drop_sink(HostAction::ReorderTabs(next_order), window, cx);
                        }
                    }
                });

            for tab in view.tabs {
                let progress = tab_progress.get(&tab.id).copied();
                tab_strip = tab_strip.child(render_tab_pill(
                    tab,
                    progress,
                    core_drag_indicator,
                    Rc::clone(&slot_rects),
                    view,
                    &glass,
                    ui_extensions,
                    sink,
                ));
            }

            if let Some(hub) = hub_for_slots {
                let slots_for_flush = Rc::clone(&slot_rects);
                tab_strip = tab_strip.child(
                    canvas(
                        move |_, _, _| {
                            let collected = std::mem::take(&mut *slots_for_flush.borrow_mut());
                            hub.update_window_tab_slots(window_id, collected);
                        },
                        |_, (), _, _| {},
                    )
                    .w(px(0.0))
                    .h(px(0.0))
                    .flex_shrink_0(),
                );
            }

            bar = bar.child(tab_strip.smooth_scroll());
        }
    } else if let Some(hub) = view.services.get::<Arc<dyn WorkspaceHub>>() {
        hub.update_window_tab_slots(view.window_id, Vec::new());
    }

    // 3b. Pinned `+ ▾` New Local Tab & Profile Switcher button immediately after the tab strip
    // so it stays reachable even when 10+ tabs overflow horizontally.
    let new_tab_sink = sink.clone();
    let profile_menu_sink = sink.clone();
    let plus_hover_bg = glass.control_hover_bg;
    let plus_active_bg = glass.control_active_bg;
    let icon_hover_fg = theme.text;
    let menu_active_bg = if local_profiles_open {
        glass.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let menu_icon_fg = if local_profiles_open {
        theme.accent
    } else {
        glass.tab_inactive_text
    };
    let chevron_target = if local_profiles_open ^ bar_bottom {
        180.0
    } else {
        0.0
    };
    let chevron_el = with_motion_value(
        "titlebar-profile-chevron",
        div().flex().items_center().justify_center(),
        chevron_target,
        view.motion,
        SpringPreset::Snappy,
        MotionTokens::DEFAULT.fast,
        move |wrap, deg| {
            wrap.child(Icon::new(IconName::ChevronDown, 12.0, menu_icon_fg).rotate_deg(deg))
        },
    )
    .channel(MotionChannel::Control);
    let tab_inactive_text = glass.tab_inactive_text;
    let comp_copy = theme.components;
    let motion_copy = *view.motion;
    let new_tab_tip = view.msg(WorkbenchKey::TooltipNewLocalTab);
    let profile_menu_tip = view.msg(WorkbenchKey::TooltipTerminalProfiles);
    bar = bar.child(
        div()
            .id("titlebar-new-tab-group")
            .ml(ui_rem(3.0))
            .h(ui_rem(ctrl_h))
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_stretch()
            .rounded(ui_rem(6.0))
            .border_1()
            .border_color(glass.subtle_border)
            .bg(glass.control_bg)
            .overflow_hidden()
            .child(with_hover_motion(
                "titlebar-new-tab-hover",
                true,
                view.motion,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), plus_hover_bg, hover_t);
                    let icon_fg = lerp_hsla(tab_inactive_text, icon_hover_fg, hover_t);
                    div()
                        .id("titlebar-new-tab")
                        .w(ui_rem(26.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(TooltipView::for_shortcut(
                            new_tab_tip,
                            if cfg!(target_os = "macos") {
                                "⌘T"
                            } else {
                                "Ctrl+Shift+T"
                            },
                            &comp_copy,
                            motion_copy,
                        ))
                        .active(move |s| s.bg(plus_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_ev, window, cx| {
                            new_tab_sink(HostAction::OpenLocalTab, window, cx);
                        })
                        .child(render_icon(IconName::Plus, ICON_TOOLBAR, icon_fg))
                },
            ))
            .child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
            )
            .child(with_hover_motion(
                "titlebar-profile-menu-hover",
                true,
                view.motion,
                move |hover_t| {
                    let bg = lerp_hsla(menu_active_bg, plus_hover_bg, hover_t);
                    div()
                        .id("titlebar-profile-menu")
                        .w(ui_rem(20.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(TooltipView::for_text(
                            profile_menu_tip,
                            &comp_copy,
                            motion_copy,
                        ))
                        .bg(bg)
                        .active(move |s| s.bg(plus_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(move |_ev, window, cx| {
                            profile_menu_sink(
                                HostAction::TogglePopover(OverlayId::new(
                                    CORE_POPOVER_LOCAL_PROFILES,
                                )),
                                window,
                                cx,
                            );
                        })
                        .child(chevron_el)
                },
            )),
    );

    // 4. Flexible Window Drag Spacer (adapts min-width on narrow viewports)
    let vp_w: f32 = view.viewport_size.width.into();
    let spacer_min_w = if vp_w < 840.0 { 16.0 } else { 32.0 };
    let spacer_drop_sink = sink.clone();
    let spacer_window_id = view.window_id;
    let spacer_ordered_ids: Vec<TabId> = view.tabs.iter().map(|t| t.id).collect();
    let spacer_tab_org: Option<Arc<dyn TabOrganizationProvider>> = view
        .services
        .get::<Arc<dyn TabOrganizationProvider>>()
        .map(|outer| Arc::clone(&*outer));
    bar = bar.child(
        div()
            .id("titlebar-drag-spacer")
            .flex_1()
            .min_w(px(spacer_min_w))
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .can_drop(|value, _, _| value.is::<TabDragPayload>())
            .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
                spacer_drop_sink(
                    HostAction::InvokeCommand(CommandId::new("core.tabs.core_drag_indicator:none")),
                    window,
                    cx,
                );
                if payload.source_window_id() == spacer_window_id {
                    if let (Some(provider), Some(&last_tab_id)) =
                        (&spacer_tab_org, spacer_ordered_ids.last())
                    {
                        for action in provider.drop_on_tab(
                            payload.clone(),
                            spacer_window_id,
                            last_tab_id,
                            true,
                        ) {
                            spacer_drop_sink(action, window, cx);
                        }
                    } else if let TabDragPayload::Tab { tab_id, .. } = payload
                        && let Some(next_order) = move_tab_to_end(&spacer_ordered_ids, *tab_id)
                    {
                        spacer_drop_sink(HostAction::ReorderTabs(next_order), window, cx);
                    }
                } else if let TabDragPayload::Tab {
                    source_window_id,
                    tab_id,
                    ..
                } = payload
                {
                    spacer_drop_sink(
                        HostAction::InvokeCommand(CommandId::new(format!(
                            "core.tabs.adopt:{source_window_id}:{tab_id}:none:1"
                        ))),
                        window,
                        cx,
                    );
                }
            }),
    );

    // 5. Right utility toolbar: active plugin right controls + optional update pill + Keep Open + Quake exit + Always on Top + Core Preferences
    let right_items = if chrome.hide_toolbar_actions {
        Vec::new()
    } else {
        ui_extensions.render_titlebar_slot(TitlebarSlot::Right, view, sink)
    };
    bar = bar.child(render_right_toolbar(
        right_items,
        always_on_top,
        quake_visor_active,
        update_badge,
        view,
        &glass,
        sink,
    ));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    if !chrome.hide_window_controls {
        bar = bar.child(render_right_platform_controls(
            theme,
            &glass,
            view,
            window_maximized,
            sink,
        ));
    }

    bar.into_any_element()
}

/// Renders the floating local terminal profiles dropdown anchored under the titlebar `+ ▾` button.
///
/// Slides smoothly **downward** from the titlebar (`PopoverEdge::Top`) on enter and glides back up
/// click-through on exit via [`PresencePhase`].
#[allow(
    clippy::too_many_arguments,
    reason = "GPUI local profiles popover threads catalog, default ID, recent workspaces, working folder selection, presence, view, and sink"
)]
pub fn render_local_profiles_popover(
    catalog: &LocalProfileCatalog,
    effective_default_id: Option<&str>,
    recent_workspaces: &RecentWorkspacesState,
    popover_working_dir: &PopoverWorkingDirSelection,
    active_local_cwd: Option<&Path>,
    presence: (PresencePhase, f32),
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let (phase, progress) = presence;
    if !phase.is_mounted() {
        return div().into_any_element();
    }

    let theme = view.theme.as_ref();
    let comp = &theme.components;
    let motion = *view.motion;
    let exiting = phase.is_exiting();
    let split_enabled = view.is_plugin_active("pawsh.split_panes");
    let hover_bg = theme.control_hover_bg;
    let default_hover_bg = comp.accent_subtle_hover();
    let action_hover_bg = theme.control_active_bg;
    let split_hover_fg = theme.text;

    let refresh_sink = sink.clone();
    let close_sink = sink.clone();
    let manage_sink = sink.clone();
    let home_dir = dirs::home_dir();

    let resolved_preview_path: Option<String> = match popover_working_dir {
        PopoverWorkingDirSelection::Default => None,
        PopoverWorkingDirSelection::CurrentTab => active_local_cwd.map(|p| {
            normalize_workspace_folder_path(&p.to_string_lossy())
                .unwrap_or_else(|| p.to_string_lossy().into_owned())
        }),
        PopoverWorkingDirSelection::Custom(path) => Some(
            normalize_workspace_folder_path(&path.to_string_lossy())
                .unwrap_or_else(|| path.to_string_lossy().into_owned()),
        ),
    };
    let selected_custom_key = match popover_working_dir {
        PopoverWorkingDirSelection::Custom(path) => {
            Some(workspace_folder_comparison_key(&path.to_string_lossy()))
        }
        PopoverWorkingDirSelection::Default | PopoverWorkingDirSelection::CurrentTab => None,
    };

    let chrome = view.chrome_layout;
    let bar_bottom = chrome.titlebar_at_bottom();
    let tb_h = if chrome.show_tab_bar {
        chrome.titlebar_height()
    } else {
        TITLEBAR_HEIGHT
    };
    let vp_w: f32 = view.viewport_size.width.into();
    let vp_h: f32 = view.viewport_size.height.into();
    let scale = view.ui_scale().max(0.5);
    let popover_w_rem = ((vp_w - 24.0) / scale).clamp(240.0, 352.0);
    let popover_max_h_rem = ((vp_h - tb_h * scale - 20.0) / scale).max(200.0);
    let popover_max_h_px = popover_max_h_rem * scale;
    let working_dir_overhead = if resolved_preview_path.is_some() {
        86.0 * scale
    } else {
        56.0 * scale
    };
    let lists_budget = (popover_max_h_px - 184.0 * scale - working_dir_overhead).max(88.0 * scale);
    let (list_max_h, workspaces_max_h) = if recent_workspaces.is_empty() {
        (
            (lists_budget - 34.0 * scale).clamp(54.0 * scale, 260.0 * scale),
            42.0 * scale,
        )
    } else {
        (
            (lists_budget * 0.44).clamp(48.0 * scale, 210.0 * scale),
            (lists_budget * 0.56).clamp(56.0 * scale, 248.0 * scale),
        )
    };

    let header = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Terminal, ICON_SM, theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(AppSettingsKey::ProfilesPopoverTitle)),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(
                    IconButton::new("profiles-popover-refresh", IconName::RefreshCw, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(exiting)
                        .tooltip(view.msg(WorkbenchKey::TooltipRefreshProfiles))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            refresh_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    "core.refresh_local_profiles",
                                )),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new("profiles-popover-close", IconName::Close, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(22.0)
                        .icon_size(ICON_SM)
                        .disabled(exiting)
                        .tooltip(view.msg(AppSettingsKey::TooltipClose))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(HostAction::ClosePopover, window, cx);
                        }),
                ),
        );

    // Working Folder selector bar — applies to any profile launched from this dropdown.
    let is_cwd_default = matches!(popover_working_dir, PopoverWorkingDirSelection::Default);
    let has_active_local_cwd = active_local_cwd.is_some();
    let is_cwd_current = matches!(popover_working_dir, PopoverWorkingDirSelection::CurrentTab)
        && has_active_local_cwd;
    let is_cwd_custom = matches!(popover_working_dir, PopoverWorkingDirSelection::Custom(_));

    let cwd_default_sink = sink.clone();
    let cwd_current_sink = sink.clone();
    let cwd_browse_sink = sink.clone();
    let current_tooltip = match active_local_cwd {
        Some(path) => {
            let display = normalize_workspace_folder_path(&path.to_string_lossy())
                .unwrap_or_else(|| path.to_string_lossy().into_owned());
            view.fmt(WorkbenchKey::working_folder_current_tooltip(
                display.as_str(),
            ))
        }
        None => view.msg(WorkbenchKey::WorkingFolderCurrentUnavailable),
    };

    let mut working_dir_section = div()
        .id("local-profiles-working-dir-bar")
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .min_w(px(0.0))
                        .child(render_icon(IconName::Folder, 12.0, theme.text_muted))
                        .child(
                            div()
                                .text_size(ui_rem(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(view.msg(WorkbenchKey::WorkingFolderLabel)),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .child(
                    Chip::new(
                        "popover-cwd-default",
                        view.msg(WorkbenchKey::WorkingFolderDefault),
                        comp,
                    )
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .active(is_cwd_default)
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cwd_default_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_POPOVER_CWD_DEFAULT)),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Chip::new(
                        "popover-cwd-current",
                        view.msg(WorkbenchKey::WorkingFolderCurrent),
                        comp,
                    )
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .active(is_cwd_current)
                    .disabled(exiting || !has_active_local_cwd)
                    .tooltip(current_tooltip)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cwd_current_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_POPOVER_CWD_CURRENT)),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Chip::new(
                        "popover-cwd-browse",
                        view.msg(WorkbenchKey::WorkingFolderBrowse),
                        comp,
                    )
                    .icon(IconName::FolderOpen)
                    .size(ControlSize::Xs)
                    .bordered(true)
                    .active(is_cwd_custom)
                    .disabled(exiting)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cwd_browse_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_POPOVER_CWD_BROWSE)),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    if let Some(preview_path) = resolved_preview_path {
        let entry_preview = WorkspaceFolderEntry {
            path: preview_path.clone(),
            pinned: false,
            last_opened_epoch_ms: 0,
            pinned_at_epoch_ms: None,
        };
        let folder_name = entry_preview.display_name().to_string();
        let parent_hint = entry_preview.parent_display(home_dir.as_deref());
        let label_text = match parent_hint {
            Some(parent) => format!("{folder_name} · {parent}"),
            None => folder_name,
        };
        let clear_sink = sink.clone();
        working_dir_section = working_dir_section.child(
            div()
                .id("popover-cwd-preview-pill")
                .w_full()
                .px(px(7.0))
                .py(px(3.5))
                .rounded(px(6.0))
                .bg(theme.accent_subtle_bg)
                .border_1()
                .border_color(comp.accent.alpha(0.28))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .tooltip(TooltipView::for_text(preview_path, comp, motion))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .overflow_hidden()
                        .child(
                            render_icon(IconName::FolderOpen, 12.0, theme.accent).flex_shrink_0(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(label_text),
                        ),
                )
                .child(
                    IconButton::new("popover-cwd-clear", IconName::Close, comp)
                        .variant(ButtonVariant::Ghost)
                        .box_size(18.0)
                        .icon_size(11.0)
                        .disabled(exiting)
                        .tooltip(view.msg(WorkbenchKey::WorkingFolderClear))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            clear_sink(
                                HostAction::InvokeCommand(CommandId::new(
                                    CORE_CMD_POPOVER_CWD_DEFAULT,
                                )),
                                window,
                                cx,
                            );
                        }),
                ),
        );
    }

    let mut list = div()
        .id("local-profiles-popover-list")
        .w_full()
        .max_h(px(list_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .smooth_scroll();

    if catalog.profiles.is_empty() {
        list = list.child(
            div()
                .px(px(8.0))
                .py(px(10.0))
                .text_size(ui_rem(12.0))
                .text_color(theme.text_muted)
                .child(view.msg(AppSettingsKey::ProfilesEmpty)),
        );
    } else {
        for (idx, profile) in catalog.profiles.iter().enumerate() {
            let is_default = effective_default_id.is_some_and(|d| d == profile.id);
            let launch_cmd =
                CommandId::new(format!("{CORE_CMD_POPOVER_LAUNCH_PROFILE_PREFIX}{idx}"));
            let split_cmd = CommandId::new(format!("{CORE_CMD_POPOVER_SPLIT_PROFILE_PREFIX}{idx}"));
            let folder_cmd = CommandId::new(format!(
                "{CORE_CMD_POPOVER_PICK_FOLDER_PROFILE_PREFIX}{idx}"
            ));
            let open_sink = sink.clone();
            let folder_sink = sink.clone();
            let split_sink = sink.clone();

            let icon_color = match profile.kind {
                LocalProfileKind::PowerShell => rgb_to_hsla(theme.palette.ansi.blue, 1.0),
                LocalProfileKind::Wsl => comp.warning,
                LocalProfileKind::VisualStudio => rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
                LocalProfileKind::Conda => rgb_to_hsla(theme.palette.ansi.green, 1.0),
                LocalProfileKind::GitBash => rgb_to_hsla(theme.palette.ansi.cyan, 1.0),
                LocalProfileKind::CommandPrompt
                | LocalProfileKind::UnixShell
                | LocalProfileKind::Custom => theme.text_muted,
            };

            let shortcut_hint = (idx < 9).then(|| {
                #[cfg(target_os = "macos")]
                {
                    format!("⌘⌥{}", idx + 1)
                }
                #[cfg(not(target_os = "macos"))]
                {
                    format!("Ctrl+Shift+{}", idx + 1)
                }
            });

            let base_bg = if is_default {
                theme.accent_subtle_bg
            } else {
                rgba(0x00000000).into()
            };
            let target_hover_bg = if is_default {
                default_hover_bg
            } else {
                hover_bg
            };
            let profile_name = profile.name.clone();
            let profile_kind = profile.kind;
            let folder_tip = view.msg(WorkbenchKey::TooltipChooseWorkingFolder);
            let split_tip = view.msg(WorkbenchKey::TooltipOpenInSplit);
            let comp_copy = *comp;
            let text_muted = theme.text_muted;
            let text_fg = theme.text;

            let row_el = with_hover_motion(
                ("local-profile-item-hover", idx),
                !exiting,
                &motion,
                move |row_hover_t| {
                    let cur_bg = lerp_hsla(base_bg, target_hover_bg, row_hover_t);
                    let mut item_el = div()
                        .id(("local-profile-item", idx))
                        .w_full()
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(6.0))
                        .bg(cur_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0));

                    if !exiting {
                        item_el = item_el.cursor_pointer().on_click(move |_, window, cx| {
                            open_sink(HostAction::InvokeCommand(launch_cmd.clone()), window, cx);
                        });
                    }

                    let folder_btn = with_hover_motion(
                        ("local-profile-folder-hover", idx),
                        !exiting,
                        &motion,
                        move |btn_hover_t| {
                            let fbg =
                                lerp_hsla(rgba(0x00000000).into(), action_hover_bg, btn_hover_t);
                            let ffg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                            let mut btn = div()
                                .id(("local-profile-folder", idx))
                                .w(ui_rem(20.0))
                                .h(ui_rem(20.0))
                                .rounded(px(4.0))
                                .bg(fbg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(TooltipView::for_text(folder_tip, &comp_copy, motion))
                                .opacity(row_hover_t)
                                .child(render_icon(IconName::FolderOpen, 12.0, ffg));

                            if !exiting {
                                btn = btn
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        folder_sink(
                                            HostAction::InvokeCommand(folder_cmd.clone()),
                                            window,
                                            cx,
                                        );
                                    });
                            }
                            btn
                        },
                    );

                    let split_btn = split_enabled.then(|| {
                        with_hover_motion(
                            ("local-profile-split-hover", idx),
                            !exiting,
                            &motion,
                            move |btn_hover_t| {
                                let sbg = lerp_hsla(
                                    rgba(0x00000000).into(),
                                    action_hover_bg,
                                    btn_hover_t,
                                );
                                let sfg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                                let mut btn = div()
                                    .id(("local-profile-split", idx))
                                    .w(ui_rem(20.0))
                                    .h(ui_rem(20.0))
                                    .rounded(px(4.0))
                                    .bg(sbg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(TooltipView::for_text(split_tip, &comp_copy, motion))
                                    .opacity(row_hover_t)
                                    .child(render_icon(IconName::SplitHorizontal, 12.0, sfg));

                                if !exiting {
                                    btn = btn
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            split_sink(
                                                HostAction::InvokeCommand(split_cmd.clone()),
                                                window,
                                                cx,
                                            );
                                        });
                                }
                                btn
                            },
                        )
                    });

                    let mut trailing = div().flex().items_center().gap(px(2.0)).flex_shrink_0();
                    if let Some(hint) = shortcut_hint {
                        trailing = trailing.child(
                            div()
                                .pr(px(2.0))
                                .whitespace_nowrap()
                                .text_size(ui_rem(10.5))
                                .text_color(text_muted)
                                .child(hint),
                        );
                    }
                    trailing = trailing.child(folder_btn);
                    if let Some(split_el) = split_btn {
                        trailing = trailing.child(split_el);
                    }

                    item_el
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .child(render_icon(
                                    local_profile_icon(profile_kind),
                                    ICON_INLINE,
                                    icon_color,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.0))
                                        .text_size(ui_rem(12.0))
                                        .font_weight(if is_default {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(text_fg)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(profile_name),
                                ),
                        )
                        .child(trailing)
                },
            );

            list = list.child(row_el);
        }
    }

    let open_picker_sink = sink.clone();
    let workspaces_header = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Folder, ICON_SM, theme.text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.msg(WorkbenchKey::WorkspaceFoldersTitle)),
                ),
        )
        .child(
            IconButton::new("workspaces-popover-open-folder", IconName::FolderOpen, comp)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .disabled(exiting)
                .tooltip_with_shortcut(
                    view.msg(WorkbenchKey::WorkspaceFoldersOpenPicker),
                    if cfg!(target_os = "macos") {
                        "⌘⇧O"
                    } else {
                        "Ctrl+Shift+O"
                    },
                )
                .motion(motion)
                .on_click(move |window, cx| {
                    open_picker_sink(
                        HostAction::InvokeCommand(CommandId::new(CORE_CMD_OPEN_FOLDER)),
                        window,
                        cx,
                    );
                }),
        );

    let mut workspaces_list = div()
        .id("local-workspaces-popover-list")
        .w_full()
        .max_h(px(workspaces_max_h))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .smooth_scroll();

    if recent_workspaces.is_empty() {
        let empty_open_sink = sink.clone();
        let empty_hint = view.msg(WorkbenchKey::WorkspaceFoldersEmpty);
        let open_label = view.msg(WorkbenchKey::WorkspaceFoldersOpenPicker);
        let text_muted = theme.text_muted;
        let accent = theme.accent;
        workspaces_list = workspaces_list.child(with_hover_motion(
            "local-workspaces-empty-hover",
            !exiting,
            &motion,
            move |hover_t| {
                let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                let mut row = div()
                    .id("local-workspaces-empty-open")
                    .w_full()
                    .px(px(8.0))
                    .py(px(6.0))
                    .rounded(px(6.0))
                    .bg(bg)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(ui_rem(11.5))
                            .text_color(text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(empty_hint),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(ui_rem(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(accent)
                            .whitespace_nowrap()
                            .child(open_label),
                    );
                if !exiting {
                    row = row.cursor_pointer().on_click(move |_, window, cx| {
                        empty_open_sink(
                            HostAction::InvokeCommand(CommandId::new(CORE_CMD_OPEN_FOLDER)),
                            window,
                            cx,
                        );
                    });
                }
                row
            },
        ));
    } else {
        let star_gold = comp.warning;
        let star_pinned_bg = comp.warning.alpha(0.14);
        let star_pinned_hover_bg = comp.warning.alpha(0.24);
        let text_muted = theme.text_muted;
        let text_fg = theme.text;
        let accent = theme.accent;
        let accent_subtle_bg = theme.accent_subtle_bg;
        let comp_copy = *comp;

        for (idx, entry) in recent_workspaces.folders.iter().enumerate() {
            let is_pinned = entry.pinned;
            let entry_key = workspace_folder_comparison_key(&entry.path);
            let is_selected_cwd = selected_custom_key
                .as_deref()
                .is_some_and(|sel| sel == entry_key);
            let folder_name = entry.display_name().to_string();
            let parent_label = entry.parent_display(home_dir.as_deref());
            let full_path = entry.path.clone();
            let open_cmd =
                CommandId::new(format!("{CORE_CMD_WORKSPACE_OPEN_PREFIX}{}", entry.path));
            let split_cmd =
                CommandId::new(format!("{CORE_CMD_WORKSPACE_SPLIT_PREFIX}{}", entry.path));
            let use_cwd_cmd = if is_selected_cwd {
                CommandId::new(CORE_CMD_POPOVER_CWD_DEFAULT)
            } else {
                CommandId::new(format!("{CORE_CMD_POPOVER_CWD_SET_PREFIX}{}", entry.path))
            };
            let pin_cmd = CommandId::new(format!(
                "{CORE_CMD_WORKSPACE_TOGGLE_PIN_PREFIX}{}",
                entry.path
            ));
            let open_sink = sink.clone();
            let use_cwd_sink = sink.clone();
            let split_sink = sink.clone();
            let pin_sink = sink.clone();
            let use_cwd_tip = if is_selected_cwd {
                view.msg(WorkbenchKey::WorkingFolderClear)
            } else {
                view.msg(WorkbenchKey::WorkingFolderUseForProfiles)
            };
            let split_tip = view.msg(WorkbenchKey::TooltipOpenInSplit);
            let pin_tip = if is_pinned {
                view.msg(WorkbenchKey::WorkspaceFoldersUnpin)
            } else {
                view.msg(WorkbenchKey::WorkspaceFoldersPin)
            };
            let folder_icon_fg = if is_selected_cwd {
                accent
            } else if is_pinned {
                star_gold
            } else {
                text_muted
            };

            let row_el = with_hover_motion(
                ("local-workspace-item-hover", idx),
                !exiting,
                &motion,
                move |row_hover_t| {
                    let row_base_bg = if is_selected_cwd {
                        accent_subtle_bg
                    } else {
                        rgba(0x00000000).into()
                    };
                    let cur_bg = lerp_hsla(row_base_bg, hover_bg, row_hover_t);
                    let mut item_el = div()
                        .id(("local-workspace-item", idx))
                        .w_full()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(6.0))
                        .bg(cur_bg)
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0));

                    if !exiting {
                        item_el = item_el.cursor_pointer().on_click(move |_, window, cx| {
                            open_sink(HostAction::InvokeCommand(open_cmd.clone()), window, cx);
                        });
                    }

                    let use_cwd_btn = with_hover_motion(
                        ("local-workspace-use-cwd-hover", idx),
                        !exiting,
                        &motion,
                        move |btn_hover_t| {
                            let ubg = if is_selected_cwd {
                                lerp_hsla(accent_subtle_bg, action_hover_bg, btn_hover_t)
                            } else {
                                lerp_hsla(rgba(0x00000000).into(), action_hover_bg, btn_hover_t)
                            };
                            let ufg = if is_selected_cwd {
                                accent
                            } else {
                                lerp_hsla(text_muted, split_hover_fg, btn_hover_t)
                            };
                            let mut btn = div()
                                .id(("local-workspace-use-cwd", idx))
                                .w(ui_rem(20.0))
                                .h(ui_rem(20.0))
                                .flex_shrink_0()
                                .rounded(px(4.0))
                                .bg(ubg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(TooltipView::for_text(use_cwd_tip, &comp_copy, motion))
                                .opacity(if is_selected_cwd { 1.0 } else { row_hover_t })
                                .child(render_icon(
                                    if is_selected_cwd {
                                        IconName::Check
                                    } else {
                                        IconName::CornerDownLeft
                                    },
                                    12.0,
                                    ufg,
                                ));

                            if !exiting {
                                btn = btn
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        use_cwd_sink(
                                            HostAction::InvokeCommand(use_cwd_cmd.clone()),
                                            window,
                                            cx,
                                        );
                                    });
                            }
                            btn
                        },
                    );

                    let split_btn = split_enabled.then(|| {
                        with_hover_motion(
                            ("local-workspace-split-hover", idx),
                            !exiting,
                            &motion,
                            move |btn_hover_t| {
                                let sbg = lerp_hsla(
                                    rgba(0x00000000).into(),
                                    action_hover_bg,
                                    btn_hover_t,
                                );
                                let sfg = lerp_hsla(text_muted, split_hover_fg, btn_hover_t);
                                let mut btn = div()
                                    .id(("local-workspace-split", idx))
                                    .w(ui_rem(20.0))
                                    .h(ui_rem(20.0))
                                    .flex_shrink_0()
                                    .rounded(px(4.0))
                                    .bg(sbg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .tooltip(TooltipView::for_text(split_tip, &comp_copy, motion))
                                    .opacity(row_hover_t)
                                    .child(render_icon(IconName::SplitHorizontal, 12.0, sfg));

                                if !exiting {
                                    btn = btn
                                        .cursor_pointer()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .on_click(move |_, window, cx| {
                                            cx.stop_propagation();
                                            split_sink(
                                                HostAction::InvokeCommand(split_cmd.clone()),
                                                window,
                                                cx,
                                            );
                                        });
                                }
                                btn
                            },
                        )
                    });

                    let star_btn = with_hover_motion(
                        ("local-workspace-pin-hover", idx),
                        !exiting,
                        &motion,
                        move |btn_hover_t| {
                            let sbg = if is_pinned {
                                lerp_hsla(star_pinned_bg, star_pinned_hover_bg, btn_hover_t)
                            } else {
                                lerp_hsla(rgba(0x00000000).into(), action_hover_bg, btn_hover_t)
                            };
                            let sfg = if is_pinned {
                                star_gold
                            } else {
                                let rest = text_muted.alpha(0.55 + 0.30 * row_hover_t);
                                lerp_hsla(rest, star_gold, btn_hover_t)
                            };
                            let mut btn = div()
                                .id(("local-workspace-pin", idx))
                                .w(ui_rem(20.0))
                                .h(ui_rem(20.0))
                                .flex_shrink_0()
                                .rounded(px(4.0))
                                .bg(sbg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .tooltip(TooltipView::for_text(pin_tip, &comp_copy, motion))
                                .child(render_icon(IconName::Star, 12.5, sfg));

                            if !exiting {
                                btn = btn
                                    .cursor_pointer()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        pin_sink(
                                            HostAction::InvokeCommand(pin_cmd.clone()),
                                            window,
                                            cx,
                                        );
                                    });
                            }
                            btn
                        },
                    );

                    let mut text_col = div()
                        .flex_1()
                        .min_w(px(0.0))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .text_size(ui_rem(12.0))
                                .font_weight(if is_pinned {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(text_fg)
                                .whitespace_nowrap()
                                .truncate()
                                .child(folder_name),
                        );

                    if let Some(parent) = parent_label {
                        text_col = text_col.child(
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .text_size(ui_rem(10.0))
                                .text_color(text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(parent),
                        );
                    }

                    let mut trailing_btns =
                        div().flex().items_center().gap(px(2.0)).flex_shrink_0();
                    trailing_btns = trailing_btns.child(use_cwd_btn);
                    if let Some(split_el) = split_btn {
                        trailing_btns = trailing_btns.child(split_el);
                    }
                    trailing_btns = trailing_btns.child(star_btn);

                    item_el
                        .child(
                            div()
                                .id(("local-workspace-label", idx))
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .flex_1()
                                .min_w(px(0.0))
                                .overflow_hidden()
                                .tooltip(TooltipView::for_text(full_path, &comp_copy, motion))
                                .child(
                                    render_icon(IconName::Folder, ICON_INLINE, folder_icon_fg)
                                        .flex_shrink_0(),
                                )
                                .child(text_col),
                        )
                        .child(trailing_btns)
                },
            );

            workspaces_list = workspaces_list.child(row_el);
        }
    }

    let new_win_sink = sink.clone();
    let new_win_label = view.msg(WorkbenchKey::ProfilesNewWindow);
    let new_win_text = theme.text;
    let new_win_icon_fg = theme.text_muted;
    let new_win_row = with_hover_motion(
        "local-profiles-new-window-hover",
        !exiting,
        &motion,
        move |hover_t| {
            let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
            let mut row = div()
                .id("local-profiles-new-window")
                .w_full()
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(bg)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(new_win_text)
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w(px(0.0))
                        .child(render_icon(
                            IconName::AppWindow,
                            ICON_INLINE,
                            new_win_icon_fg,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .whitespace_nowrap()
                                .truncate()
                                .child(new_win_label),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(ui_rem(10.5))
                        .text_color(new_win_icon_fg)
                        .child(if cfg!(target_os = "macos") {
                            "⌘N"
                        } else {
                            "Ctrl+Shift+N"
                        }),
                );
            if !exiting {
                row = row.cursor_pointer().on_click(move |_, window, cx| {
                    new_win_sink(HostAction::ClosePopover, window, cx);
                    new_win_sink(HostAction::OpenNewWindow, window, cx);
                });
            }
            row
        },
    );

    let manage_label = view.msg(AppSettingsKey::ProfilesManage);
    let manage_accent = theme.accent;
    let manage_row = with_hover_motion(
        "local-profiles-open-settings-hover",
        !exiting,
        &motion,
        move |hover_t| {
            let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
            let mut row = div()
                .id("local-profiles-open-settings")
                .w_full()
                .flex_shrink_0()
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(6.0))
                .bg(bg)
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(manage_accent)
                .child(render_icon(IconName::Settings, ICON_INLINE, manage_accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .child(manage_label),
                );
            if !exiting {
                row = row.cursor_pointer().on_click(move |_, window, cx| {
                    manage_sink(HostAction::ClosePopover, window, cx);
                    manage_sink(
                        HostAction::OpenSettingsTab("terminal".to_string()),
                        window,
                        cx,
                    );
                });
            }
            row
        },
    );

    let popover = Popover::new("local-profiles-popover", comp)
        .edge(if bar_bottom {
            PopoverEdge::Bottom
        } else {
            PopoverEdge::Top
        })
        .width(popover_w_rem)
        .max_height(popover_max_h_rem)
        .padding(10.0)
        .presence(phase, progress)
        .motion(motion)
        .child(header)
        .child(working_dir_section)
        .child(Divider::horizontal(comp))
        .child(list)
        .child(Divider::horizontal(comp))
        .child(workspaces_header)
        .child(workspaces_list)
        .child(Divider::horizontal(comp))
        .child(new_win_row)
        .child(manage_row);

    let tab_count = if view.active_sessions_display.shows_top_tabs() || chrome.hide_sidebars {
        f32::from(u16::try_from(view.tabs.len()).unwrap_or(u16::MAX))
    } else {
        0.0
    };
    let compact_left_inset = (cfg!(target_os = "macos") && bar_bottom)
        || (!cfg!(target_os = "macos") && chrome.hide_window_controls);
    let base_left = if compact_left_inset {
        16.0_f32
    } else if cfg!(target_os = "macos") {
        96.0_f32
    } else {
        56.0_f32
    };
    let popover_w_px = popover_w_rem * scale;
    let max_left = (vp_w - popover_w_px - 12.0).max(12.0);
    let est_left = (base_left * scale + tab_count * 144.0 * scale).clamp(12.0, max_left);

    let mut anchor = div().absolute().left(px(est_left));
    anchor = if bar_bottom {
        anchor.bottom(ui_rem(tb_h + 4.0))
    } else {
        anchor.top(ui_rem(tb_h + 4.0))
    };
    anchor = anchor.child(popover);

    if !exiting {
        anchor = anchor
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation());
    }

    anchor.into_any_element()
}

fn render_left_platform_inset(theme: &ResolvedTheme, compact: bool) -> AnyElement {
    if compact {
        return div()
            .id("titlebar-compact-spacer")
            .w(px(8.0))
            .h_full()
            .flex_shrink_0()
            .window_control_area(WindowControlArea::Drag)
            .into_any_element();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = theme;
        div()
            .id("titlebar-macos-spacer")
            .w(px(MACOS_TRAFFIC_LIGHT_INSET))
            .h_full()
            .flex_shrink_0()
            .window_control_area(WindowControlArea::Drag)
            .into_any_element()
    }

    #[cfg(not(target_os = "macos"))]
    {
        div()
            .id("titlebar-brand-spacer")
            .w(px(NON_MACOS_LEFT_BRAND_INSET))
            .h_full()
            .flex_shrink_0()
            .pl(px(10.0))
            .pr(px(8.0))
            .flex()
            .items_center()
            .justify_center()
            .window_control_area(WindowControlArea::Drag)
            .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent))
            .into_any_element()
    }
}

/// Floating translucent drag preview used by Core's built-in tab strip when `pawsh.tabs` is off.
struct CoreTabDragPreview {
    label: SharedString,
    accent: Hsla,
    bg: Hsla,
    fg: Hsla,
    border: Hsla,
    workspace_hub: Option<Arc<dyn WorkspaceHub>>,
    detach_label: SharedString,
    dock_label: SharedString,
}

impl Render for CoreTabDragPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mode = self
            .workspace_hub
            .as_ref()
            .map_or(TabDragVisualMode::InWindow, |hub| {
                hub.active_tab_drag_visual_mode()
            });
        let mut pill = div()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(7.0))
            .bg(self.bg.alpha(0.94))
            .border_1()
            .border_color(self.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(self.accent),
            )
            .child(
                div()
                    .max_w(ui_rem(180.0))
                    .min_w(px(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .truncate()
                    .child(self.label.clone()),
            );

        let badge_text = match mode {
            TabDragVisualMode::InWindow => None,
            TabDragVisualMode::DetachNewWindow => Some(self.detach_label.clone()),
            TabDragVisualMode::DockIntoWindow => Some(self.dock_label.clone()),
        };
        if let Some(text) = badge_text {
            pill = pill.child(
                div()
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded_full()
                    .bg(self.accent.alpha(0.24))
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.fg)
                    .whitespace_nowrap()
                    .child(text),
            );
        }
        pill
    }
}

fn reorder_tab_relative(
    order: &[TabId],
    dragged: TabId,
    target: TabId,
    after: bool,
) -> Option<Vec<TabId>> {
    if dragged == target || order.len() <= 1 {
        return None;
    }
    let mut next: Vec<TabId> = order.iter().copied().filter(|&id| id != dragged).collect();
    let idx = next.iter().position(|&id| id == target)?;
    let insert_idx = if after { idx + 1 } else { idx };
    next.insert(insert_idx.min(next.len()), dragged);
    (next != order).then_some(next)
}

fn move_tab_to_end(order: &[TabId], dragged: TabId) -> Option<Vec<TabId>> {
    if order.len() <= 1 || order.last().copied() == Some(dragged) {
        return None;
    }
    let mut next: Vec<TabId> = order.iter().copied().filter(|&id| id != dragged).collect();
    if next.len() == order.len() {
        return None;
    }
    next.push(dragged);
    Some(next)
}

#[allow(
    clippy::too_many_arguments,
    reason = "GPUI tab pill renderer threads tab summary, progress, drag state, theme tokens, and sink"
)]
fn render_tab_pill(
    tab: &TabSummary,
    progress: Option<TerminalProgressUpdate>,
    drag_indicator: Option<TabDropIndicator>,
    slot_rects: Rc<RefCell<Vec<TabSlotRect>>>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let is_remote = tab.transport_id != LOCAL_TRANSPORT_ID;

    let mut comp_theme = theme.components;
    comp_theme.elevated = glass.tab_active_bg;
    comp_theme.border_subtle = glass.subtle_border;
    comp_theme.specular_rim = glass.specular_top;
    comp_theme.control_hover = glass.control_hover_bg;
    comp_theme.text_muted = glass.tab_inactive_text;
    if !view.window_focused {
        comp_theme.text = glass.tab_inactive_text;
    }

    let env_tab_accent = if tab.is_active {
        view.active_env_style.and_then(|s| s.tab_accent)
    } else {
        None
    };
    if let Some(rgb) = env_tab_accent {
        comp_theme.accent = rgb_to_hsla(rgb, if view.window_focused { 1.0 } else { 0.45 });
    } else if let Some(tag_color) = resolve_color_tag(tab.color_tag.as_deref(), theme) {
        comp_theme.accent = if view.window_focused {
            tag_color
        } else {
            tag_color.alpha(0.45)
        };
    } else if !view.window_focused {
        comp_theme.accent = rgb_to_hsla(theme.palette.colors.accent, 0.40);
    }

    let leading_icon = match &tab.icon_path {
        Some(path) => IconSource::from(path.clone()),
        None => IconSource::from(IconName::Terminal),
    };

    let select_sink = sink.clone();
    let mid_close_sink = sink.clone();
    let close_sink = sink.clone();

    let mut pill = TabPill::new(
        ElementId::from(("tab-pill", tab_num)),
        tab.title.clone(),
        tab.is_active,
        &comp_theme,
    )
    .icon(leading_icon)
    .close_icon(IconName::Close)
    .close_tooltip_with_shortcut(
        view.msg(WorkbenchKey::TooltipCloseTab),
        if cfg!(target_os = "macos") {
            "⌘W"
        } else {
            "Ctrl+Shift+W"
        },
    )
    .animate_enter(true)
    .min_width(116.0)
    .max_width(210.0)
    .height(if view.chrome_layout.compact_bars {
        22.0
    } else {
        26.0
    })
    .motion(*view.motion)
    .on_select(move |window, cx| {
        select_sink(HostAction::SelectTab(tab_id), window, cx);
    })
    .on_close(move |window, cx| {
        close_sink(HostAction::CloseTab(tab_id), window, cx);
    });

    if is_remote || !matches!(tab.connection_state, ConnectionState::Connected) {
        pill = pill.status_color(status_dot_color(&tab.connection_state, theme));
    }

    let badges = ui_extensions.render_tab_badges(tab, view);
    if !badges.is_empty() {
        let mut badge_row = div().flex().items_center().gap(px(4.0));
        for b in badges {
            badge_row = badge_row.child(b);
        }
        pill = pill.badge(badge_row);
    }

    let source_window_id = view.window_id;
    let drag_payload = TabDragPayload::Tab {
        source_window_id,
        tab_id,
        title: tab.title.clone(),
        color: tab.color_tag.clone(),
        pinned: false,
    };
    let preview_accent = comp_theme.accent;
    let preview_bg = theme.components.popover_bg;
    let preview_fg = theme.components.text;
    let preview_border = preview_accent.alpha(0.65);
    let preview_hub = view
        .services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|outer| Arc::clone(&*outer));
    let detach_label: SharedString = view.msg(WorkbenchKey::DragBadgeNewWindow);
    let dock_label: SharedString = view.msg(WorkbenchKey::DragBadgeMoveToWindow);
    let drag_move_sink = sink.clone();
    let drop_sink = sink.clone();
    let ordered_ids: Vec<TabId> = view.tabs.iter().map(|t| t.id).collect();
    let is_drop_before = drag_indicator == Some(TabDropIndicator::BeforeTab(tab_id));
    let is_drop_after = drag_indicator == Some(TabDropIndicator::AfterTab(tab_id));

    let mut wrap = div()
        .id(ElementId::from(("tab-wrap", tab_num)))
        .relative()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_mouse_down(MouseButton::Middle, move |_ev, window, cx| {
            cx.stop_propagation();
            mid_close_sink(HostAction::CloseTab(tab_id), window, cx);
        })
        .on_drag(drag_payload, move |payload, _, _, cx| {
            let label = match payload {
                TabDragPayload::Tab { title, .. } => title.clone(),
                TabDragPayload::Group { name, .. } => name.clone(),
            };
            cx.new(|_| CoreTabDragPreview {
                label: SharedString::from(label),
                accent: preview_accent,
                bg: preview_bg,
                fg: preview_fg,
                border: preview_border,
                workspace_hub: preview_hub.clone(),
                detach_label: detach_label.clone(),
                dock_label: dock_label.clone(),
            })
        })
        .can_drop(|value, _, _| value.is::<TabDragPayload>())
        .on_drag_move::<TabDragPayload>(move |ev: &DragMoveEvent<TabDragPayload>, window, cx| {
            if !ev.bounds.contains(&ev.event.position) {
                return;
            }
            if let TabDragPayload::Tab {
                tab_id: dragged, ..
            } = ev.drag(cx)
                && *dragged == tab_id
            {
                return;
            }
            let mid_x = f32::from(ev.bounds.origin.x) + f32::from(ev.bounds.size.width) * 0.5;
            let after = f32::from(ev.event.position.x) >= mid_x;
            let indicator = if after {
                TabDropIndicator::AfterTab(tab_id)
            } else {
                TabDropIndicator::BeforeTab(tab_id)
            };
            if drag_indicator != Some(indicator) {
                let kind = if after { "after" } else { "before" };
                drag_move_sink(
                    HostAction::InvokeCommand(CommandId::new(format!(
                        "core.tabs.core_drag_indicator:{kind}:{tab_id}"
                    ))),
                    window,
                    cx,
                );
            }
        })
        .on_drop::<TabDragPayload>(move |payload: &TabDragPayload, window, cx| {
            let place_after =
                matches!(drag_indicator, Some(TabDropIndicator::AfterTab(tid)) if tid == tab_id);
            drop_sink(
                HostAction::InvokeCommand(CommandId::new("core.tabs.core_drag_indicator:none")),
                window,
                cx,
            );
            if let TabDragPayload::Tab {
                source_window_id: src_win,
                tab_id: dragged_id,
                ..
            } = payload
            {
                if *src_win != source_window_id {
                    drop_sink(
                        HostAction::InvokeCommand(CommandId::new(format!(
                            "core.tabs.adopt:{src_win}:{dragged_id}:{tab_id}:{}",
                            usize::from(place_after),
                        ))),
                        window,
                        cx,
                    );
                } else if let Some(next_order) =
                    reorder_tab_relative(&ordered_ids, *dragged_id, tab_id, place_after)
                {
                    drop_sink(HostAction::ReorderTabs(next_order), window, cx);
                }
            }
        })
        .child(pill)
        .child(
            canvas(
                move |bounds, _, _| {
                    slot_rects.borrow_mut().push(TabSlotRect {
                        tab_id,
                        left: f32::from(bounds.origin.x),
                        top: f32::from(bounds.origin.y),
                        right: f32::from(bounds.origin.x + bounds.size.width),
                        bottom: f32::from(bounds.origin.y + bounds.size.height),
                    });
                },
                |_, (), _, _| {},
            )
            .absolute()
            .inset_0(),
        );

    // Subtle 2px bottom OSC 9;4 progress bar overlay in Core fallback tab strip (P0.3).
    if let Some(prog) = progress.map(TerminalProgressUpdate::clamped)
        && prog.state != TerminalProgressState::Hidden
    {
        let (bar_color, frac) = match prog.state {
            TerminalProgressState::Normal => (
                theme.components.accent,
                f32::from(prog.progress.unwrap_or(0)) / 100.0,
            ),
            TerminalProgressState::Error => (
                theme.components.danger,
                f32::from(prog.progress.unwrap_or(100)) / 100.0,
            ),
            TerminalProgressState::Paused => (
                theme.components.warning,
                f32::from(prog.progress.unwrap_or(50)) / 100.0,
            ),
            TerminalProgressState::Indeterminate => (theme.components.accent, 0.42),
            TerminalProgressState::Hidden => (theme.components.accent, 0.0),
        };
        let fill_frac = (frac.clamp(0.08, 1.0) * 100.0).round() / 100.0;
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(4.0))
                .right(px(4.0))
                .bottom(px(1.0))
                .h(px(2.0))
                .rounded_full()
                .bg(theme.components.border_subtle.alpha(0.35))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(gpui_kit::relative(fill_frac))
                        .rounded_full()
                        .bg(bar_color),
                ),
        );
    }

    if is_drop_before {
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(-2.0))
                .top(px(2.0))
                .bottom(px(2.0))
                .w(px(2.5))
                .rounded_full()
                .bg(theme.accent),
        );
    }
    if is_drop_after {
        wrap = wrap.child(
            div()
                .absolute()
                .right(px(-2.0))
                .top(px(2.0))
                .bottom(px(2.0))
                .w(px(2.5))
                .rounded_full()
                .bg(theme.accent),
        );
    }

    wrap.into_any_element()
}

fn render_right_toolbar(
    plugin_items: Vec<AnyElement>,
    always_on_top: bool,
    quake_visor_active: bool,
    update_badge: Option<&TitlebarUpdateBadge>,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let chrome = view.chrome_layout;
    let btn_box = if chrome.compact_bars { 22.0 } else { 26.0 };
    let hover_bg = glass.control_hover_bg;
    let icon_fg = glass.tab_inactive_text;
    let settings_sink = sink.clone();

    #[cfg(target_os = "macos")]
    let trailing_pad = px(10.0);
    #[cfg(not(target_os = "macos"))]
    let trailing_pad = px(6.0);

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(2.0))
        .pr(trailing_pad)
        .flex_shrink_0();

    // Compact Visual Environment Isolation badge pill (Feature 15) when active session is tagged.
    let vp_w: f32 = view.viewport_size.width.into();
    let badge_max_w = if vp_w < 840.0 { 64.0 } else { 96.0 };
    if let Some(env) = view.active_env_style
        && !env.label.trim().is_empty()
    {
        let badge_rgb = env
            .border_color
            .or(env.titlebar_tint)
            .unwrap_or(theme.palette.colors.accent);
        row = row.child(
            div()
                .id("titlebar-env-badge")
                .h(ui_rem(20.0))
                .max_w(ui_rem(badge_max_w))
                .px(ui_rem(7.0))
                .mr(ui_rem(4.0))
                .rounded(ui_rem(5.0))
                .bg(rgb_to_hsla(badge_rgb, 0.22))
                .border_1()
                .border_color(rgb_to_hsla(badge_rgb, 0.65))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(4.0))
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(
                    div()
                        .w(px(5.0))
                        .h(px(5.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(rgb_to_hsla(badge_rgb, 1.0)),
                )
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(ui_rem(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(env.label.clone()),
                ),
        );
    }

    if !chrome.hide_toolbar_actions && !plugin_items.is_empty() {
        let mut plugin_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            });
        for item in plugin_items {
            plugin_group = plugin_group.child(item);
        }
        row = row.child(plugin_group);
    }

    if !chrome.hide_toolbar_actions
        && let Some(badge) = update_badge
    {
        let tone = if badge.ready_to_install {
            Tone::Success
        } else {
            Tone::Accent
        };
        let (badge_bg, badge_fg, badge_border) = theme.components.tone_colors(tone);
        let badge_hover = badge_bg.alpha((badge_bg.a + 0.10).min(0.45));
        let badge_active = badge_bg.alpha((badge_bg.a + 0.16).min(0.55));
        let badge_icon = if badge.ready_to_install {
            IconName::Check
        } else if badge.downloading {
            IconName::RefreshCw
        } else {
            IconName::Download
        };
        let badge_sink = sink.clone();
        let badge_label = badge.label.clone();
        let comp_copy = theme.components;
        let motion_copy = *view.motion;
        let badge_max_w = if vp_w < 840.0 { 96.0 } else { 140.0 };
        row = row.child(with_hover_motion(
            "titlebar-update-badge-hover",
            true,
            view.motion,
            move |hover_t| {
                let cur_bg = lerp_hsla(badge_bg, badge_hover, hover_t);
                div()
                    .id("titlebar-update-badge")
                    .h(ui_rem(24.0))
                    .max_w(ui_rem(badge_max_w))
                    .px(ui_rem(7.0))
                    .mr(ui_rem(3.0))
                    .flex_shrink_0()
                    .overflow_hidden()
                    .rounded(ui_rem(6.0))
                    .bg(cur_bg)
                    .border_1()
                    .border_color(badge_border)
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .tooltip(TooltipView::for_text(
                        badge_label.clone(),
                        &comp_copy,
                        motion_copy,
                    ))
                    .active(move |s| s.bg(badge_active))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(move |_ev, window, cx| {
                        badge_sink(
                            HostAction::OpenSettingsTab(
                                crate::core_settings::TAB_ABOUT.to_string(),
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(render_icon(badge_icon, 11.5, badge_fg))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(ui_rem(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(badge_label),
                    )
            },
        ));
    }

    // Core New Window, optional Keep Visor Open pin, Exit Quake Mode, Always-on-Top pin & Preferences buttons.
    let mut settings_theme = theme.components;
    settings_theme.control_hover = hover_bg;
    settings_theme.text_muted = icon_fg;
    if quake_visor_active && chrome.hide_on_blur {
        let keep_open_sink = sink.clone();
        let pinned = chrome.keep_open_pinned;
        let keep_open_tip = if pinned {
            view.msg(WorkbenchKey::TooltipQuakeKeepOpenUnpin)
        } else {
            view.msg(WorkbenchKey::TooltipQuakeKeepOpenPin)
        };
        row = row.child(
            div()
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    IconButton::new(
                        "titlebar-quake-keep-open",
                        if pinned {
                            IconName::Lock
                        } else {
                            IconName::Unlock
                        },
                        &settings_theme,
                    )
                    .variant(ButtonVariant::Ghost)
                    .box_size(btn_box)
                    .icon_size(ICON_SM)
                    .active(pinned)
                    .tooltip(keep_open_tip)
                    .motion(*view.motion)
                    .on_click(move |window, cx| {
                        keep_open_sink(
                            HostAction::InvokeCommand(CommandId::new(
                                "core.quake_toggle_keep_open",
                            )),
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }
    if quake_visor_active {
        let exit_quake_sink = sink.clone();
        row = row.child(
            div()
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .child(
                    IconButton::new(
                        "titlebar-exit-quake",
                        IconName::PanelTopOpen,
                        &settings_theme,
                    )
                    .variant(ButtonVariant::Ghost)
                    .box_size(btn_box)
                    .icon_size(ICON_SM)
                    .active(true)
                    .tooltip(view.msg(WorkbenchKey::TooltipExitQuakeMode))
                    .motion(*view.motion)
                    .on_click(move |window, cx| {
                        exit_quake_sink(
                            HostAction::InvokeCommand(CommandId::new("core.exit_quake_mode")),
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }
    if !chrome.hide_toolbar_actions {
        let new_win_sink = sink.clone();
        let pin_sink = sink.clone();
        let pin_tip = if always_on_top {
            view.msg(WorkbenchKey::TooltipUnpinAlwaysOnTop)
        } else {
            view.msg(WorkbenchKey::TooltipAlwaysOnTop)
        };
        row = row
            .child(
                div()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        IconButton::new(
                            "titlebar-new-window",
                            IconName::AppWindow,
                            &settings_theme,
                        )
                        .variant(ButtonVariant::Ghost)
                        .box_size(btn_box)
                        .icon_size(ICON_SM)
                        .tooltip_with_shortcut(
                            view.msg(WorkbenchKey::TooltipNewWindow),
                            if cfg!(target_os = "macos") {
                                "⌘N"
                            } else {
                                "Ctrl+Shift+N"
                            },
                        )
                        .motion(*view.motion)
                        .on_click(move |window, cx| {
                            new_win_sink(HostAction::OpenNewWindow, window, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        IconButton::new("titlebar-always-on-top", IconName::Pin, &settings_theme)
                            .variant(ButtonVariant::Ghost)
                            .box_size(btn_box)
                            .icon_size(ICON_SM)
                            .active(always_on_top)
                            .tooltip_with_shortcut(
                                pin_tip,
                                if cfg!(target_os = "macos") {
                                    "⌘⌥P"
                                } else {
                                    "Ctrl+Alt+P"
                                },
                            )
                            .motion(*view.motion)
                            .on_click(move |window, cx| {
                                pin_sink(
                                    HostAction::InvokeCommand(CommandId::new(
                                        "core.toggle_always_on_top",
                                    )),
                                    window,
                                    cx,
                                );
                            }),
                    ),
            );
    }
    row.child(
        div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                IconButton::new("titlebar-settings", IconName::Settings, &settings_theme)
                    .variant(ButtonVariant::Ghost)
                    .box_size(btn_box)
                    .icon_size(ICON_TOOLBAR)
                    .active(view.settings_open)
                    .tooltip_with_shortcut(
                        view.msg(WorkbenchKey::TooltipPreferences),
                        if cfg!(target_os = "macos") {
                            "⌘,"
                        } else {
                            "Ctrl+,"
                        },
                    )
                    .motion(*view.motion)
                    .on_click(move |window, cx| {
                        settings_sink(HostAction::ToggleSettings, window, cx);
                    }),
            ),
    )
    .into_any_element()
}

fn render_right_platform_controls(
    theme: &ResolvedTheme,
    glass: &GlassTokens,
    view: &WorkspaceRenderView<'_>,
    window_maximized: bool,
    sink: &HostActionSink,
) -> AnyElement {
    let policy = *view.motion;
    let _ = (policy, window_maximized);
    #[cfg(target_os = "macos")]
    {
        let _ = (theme, glass, sink);
        div().into_any_element()
    }

    #[cfg(target_os = "windows")]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let active_bg = glass.control_active_bg;
        let close_hover_bg: Hsla = rgba(0xE81123FF).into();
        let close_active_bg: Hsla = rgba(0xC50F1FFF).into();
        let icon_fg = if view.window_focused {
            theme.text_muted
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_hover_fg = theme.text;
        let max_icon = if window_maximized {
            IconName::Restore
        } else {
            IconName::WindowMaximize
        };

        let comp_copy = theme.components;
        let min_tip = view.msg(WorkbenchKey::TooltipMinimize);
        let max_tip = view.msg(WorkbenchKey::TooltipMaximize);
        let close_tip = view.msg(WorkbenchKey::TooltipCloseWindow);

        div()
            .flex()
            .flex_row()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .h_full()
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
            )
            .child(with_hover_motion(
                "win-ctrl-min-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("win-ctrl-min")
                        .w(px(46.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Min)
                        .tooltip(TooltipView::for_text(min_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            min_sink(HostAction::WindowMinimize, window, cx);
                        })
                        .child(render_icon(IconName::Minimize, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "win-ctrl-max-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("win-ctrl-max")
                        .w(px(46.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Max)
                        .tooltip(TooltipView::for_text(max_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            max_sink(HostAction::WindowMaximize, window, cx);
                        })
                        .child(render_icon(max_icon, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "win-ctrl-close-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, gpui_kit::white(), hover_t);
                    div()
                        .id("win-ctrl-close")
                        .w(px(46.0))
                        .h_full()
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(TooltipView::for_text(close_tip, &comp_copy, policy))
                        .active(move |s| s.bg(close_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            close_sink(HostAction::WindowClose, window, cx);
                        })
                        .child(render_icon(IconName::Close, ICON_SM, fg))
                },
            ))
            .into_any_element()
    }

    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    {
        let min_sink = sink.clone();
        let max_sink = sink.clone();
        let close_sink = sink.clone();
        let hover_bg = glass.control_hover_bg;
        let active_bg = glass.control_active_bg;
        let close_hover_bg = rgb_to_hsla(theme.palette.colors.danger, 0.88);
        let close_active_bg = rgb_to_hsla(theme.palette.colors.danger, 1.0);
        let icon_fg = if view.window_focused {
            theme.text_muted
        } else {
            theme.text_muted.alpha(0.55)
        };
        let icon_hover_fg = theme.text;
        let max_icon = if window_maximized {
            IconName::Restore
        } else {
            IconName::WindowMaximize
        };

        let comp_copy = theme.components;
        let min_tip = view.msg(WorkbenchKey::TooltipMinimize);
        let max_tip = view.msg(WorkbenchKey::TooltipMaximize);
        let close_tip = view.msg(WorkbenchKey::TooltipCloseWindow);
        let linux_btn = if view.chrome_layout.compact_bars {
            24.0
        } else {
            28.0
        };

        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pr(px(8.0))
            .h_full()
            .flex_shrink_0()
            .child(
                div()
                    .h_full()
                    .px(px(4.0))
                    .flex()
                    .items_center()
                    .window_control_area(WindowControlArea::Drag)
                    .child(div().w(px(1.0)).h(px(14.0)).bg(glass.divider)),
            )
            .child(with_hover_motion(
                "linux-ctrl-min-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("linux-ctrl-min")
                        .w(ui_rem(linux_btn))
                        .h(ui_rem(linux_btn))
                        .rounded(px(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Min)
                        .tooltip(TooltipView::for_text(min_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            min_sink(HostAction::WindowMinimize, window, cx);
                        })
                        .child(render_icon(IconName::Minimize, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "linux-ctrl-max-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, icon_hover_fg, hover_t);
                    div()
                        .id("linux-ctrl-max")
                        .w(ui_rem(linux_btn))
                        .h(ui_rem(linux_btn))
                        .rounded(px(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Max)
                        .tooltip(TooltipView::for_text(max_tip, &comp_copy, policy))
                        .active(move |s| s.bg(active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            max_sink(HostAction::WindowMaximize, window, cx);
                        })
                        .child(render_icon(max_icon, ICON_SM, fg))
                },
            ))
            .child(with_hover_motion(
                "linux-ctrl-close-hover",
                true,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                    let fg = lerp_hsla(icon_fg, gpui_kit::white(), hover_t);
                    div()
                        .id("linux-ctrl-close")
                        .w(ui_rem(linux_btn))
                        .h(ui_rem(linux_btn))
                        .rounded(px(6.0))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(TooltipView::for_text(close_tip, &comp_copy, policy))
                        .active(move |s| s.bg(close_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_ev, window, cx| {
                            close_sink(HostAction::WindowClose, window, cx);
                        })
                        .child(render_icon(IconName::Close, ICON_SM, fg))
                },
            ))
            .into_any_element()
    }
}
