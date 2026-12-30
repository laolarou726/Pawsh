//! Minimal 38px Core frameless titlebar with plugin anchor slots (`TitlebarSlot::Left` /
//! `TitlebarSlot::Right`), zero-alloc tuple `ElementId` tab pills, and preserved
//! cross-platform window controls and brand emblem (`IconName::Pawsh`).

use crate::i18n::WorkbenchKey;
pub use crate::workbench::local_profiles_popover::render_local_profiles_popover;
use gpui_kit::{
    AnyElement, AppContext, Context, DragMoveEvent, ElementId, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Render, SharedString,
    StatefulInteractiveElement, Styled, Window, WindowControlArea, canvas, div, px, rgba,
};
use pawsh_components::{ButtonVariant, Icon, IconButton, IconSource, TabPill, Tone, TooltipView};
use pawsh_core::{LOCAL_TRANSPORT_ID, PluginId, TabId};
use pawsh_motion::{
    MotionChannel, MotionTokens, SmoothScrollExt, SpringPreset, lerp_hsla, with_hover_motion,
    with_motion_value,
};
use pawsh_plugin_api::{
    CommandId, HostAction, OverlayId, TabDragPayload, TabDragVisualMode, TabDropIndicator,
    TabOrganizationProvider, TabSlotRect, TerminalProgressState, TerminalProgressUpdate,
    TitlebarButtonDescriptor, TitlebarSlot, WorkspaceHub,
};
use pawsh_term::LocalProfileKind;
use pawsh_ui::icons::{ICON_TOOLBAR, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, resolve_color_tag, rgb_to_hsla, status_dot_color};
use pawsh_ui::ui_rem;
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
#[cfg(not(target_os = "macos"))]
use pawsh_ui::window_chrome::NON_MACOS_LEFT_BRAND_INSET;
use pawsh_ui::window_chrome::{WindowControls, handle_titlebar_drag_mouse_down};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, HostActionSink, TabSummary, UiExtensionRegistry,
    WorkspaceRenderView,
};
use std::cell::RefCell;
use std::collections::HashMap;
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

/// Stable ID for Core's titlebar "New Window" button.
pub const CORE_TITLEBAR_BTN_NEW_WINDOW: &str = "core.new_window";

/// Stable ID for Core's titlebar "Always on Top" pin button.
pub const CORE_TITLEBAR_BTN_ALWAYS_ON_TOP: &str = "core.always_on_top";

/// Returns Core's user-toggleable titlebar button descriptors (Preferences always remains visible).
pub fn core_titlebar_buttons() -> Vec<TitlebarButtonDescriptor> {
    let core_owner = PluginId::from("pawsh.core");
    vec![
        TitlebarButtonDescriptor {
            id: CORE_TITLEBAR_BTN_NEW_WINDOW.to_string(),
            owner: core_owner.clone(),
            slot: TitlebarSlot::Right,
            label: WorkbenchKey::TooltipNewWindow.key().to_string(),
            icon_path: Some(IconName::AppWindow.asset_path().to_string()),
        },
        TitlebarButtonDescriptor {
            id: CORE_TITLEBAR_BTN_ALWAYS_ON_TOP.to_string(),
            owner: core_owner,
            slot: TitlebarSlot::Right,
            label: WorkbenchKey::TooltipAlwaysOnTop.key().to_string(),
            icon_path: Some(IconName::Pin.asset_path().to_string()),
        },
    ]
}

/// Returns all user-toggleable titlebar button descriptors (active plugins + Core buttons).
pub fn all_titlebar_buttons(ui_extensions: &UiExtensionRegistry) -> Vec<TitlebarButtonDescriptor> {
    let mut out = ui_extensions.titlebar_buttons().to_vec();
    out.extend(core_titlebar_buttons());
    out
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

/// Renders Core's minimal 38px titlebar with Core-mode tab drag insertion indicator support.
///
/// When all plugins are disabled, ONLY platform insets, the Core tab strip, `+` New Local
/// Tab, drag spacer, New Window, Always on Top, Core `⚙` Preferences button, and native
/// platform window controls appear.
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
    hidden_titlebar_buttons: &[String],
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let chrome = view.chrome_layout;
    let cm = view.chrome_metrics();
    let bar_h = if chrome.show_tab_bar {
        chrome.titlebar_height()
    } else {
        cm.titlebar_h
    };
    let ctrl_h = cm.titlebar_btn_box;
    let bar_bottom = chrome.titlebar_at_bottom();
    let env_style = view
        .active_env_style
        .map(pawsh_core::EnvironmentVisualStyle::clamped);
    let divider_color = env_style
        .as_ref()
        .and_then(|s| s.border_color)
        .map_or(theme.divider_hairline, |rgb| rgb_to_hsla(rgb, 0.45));

    let mut bar = div()
        .id("pawsh-titlebar")
        .h(ui_rem(bar_h))
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_row()
        .items_center()
        .bg(theme.titlebar_bg)
        .border_color(divider_color)
        .relative()
        .on_mouse_down(MouseButton::Left, |ev, window, _| {
            handle_titlebar_drag_mouse_down(ev, window);
        })
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            theme.titlebar_bg,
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
        ui_extensions.render_titlebar_slot_filtered(
            TitlebarSlot::Left,
            view,
            hidden_titlebar_buttons,
            sink,
        )
    };
    if !left_items.is_empty() {
        let mut left_group = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(2.0))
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
                .px(ui_rem(6.0))
                .flex()
                .items_center()
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(div().w(px(1.0)).h(ui_rem(14.0)).bg(theme.divider_hairline)),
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
                .gap(ui_rem(3.0))
                .h_full()
                .py(ui_rem(cm.tab_strip_py))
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
                    match payload {
                        TabDragPayload::Tab {
                            source_window_id,
                            tab_id,
                            ..
                        } => {
                            if *source_window_id != window_id {
                                strip_drop_sink(
                                    HostAction::InvokeCommand(CommandId::new(format!(
                                        "core.tabs.adopt:{source_window_id}:{tab_id}:none:1"
                                    ))),
                                    window,
                                    cx,
                                );
                            } else if let Some(next_order) = move_tab_to_end(&ordered_ids, *tab_id)
                            {
                                strip_drop_sink(HostAction::ReorderTabs(next_order), window, cx);
                            }
                        }
                        TabDragPayload::Pane {
                            source_window_id,
                            pane_id,
                            ..
                        } if *source_window_id == window_id => {
                            strip_drop_sink(
                                HostAction::BreakPaneToTab {
                                    pane_id: *pane_id,
                                    target_tab_id: None,
                                    place_after: true,
                                },
                                window,
                                cx,
                            );
                        }
                        TabDragPayload::Group { .. } | TabDragPayload::Pane { .. } => {}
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
    let plus_hover_bg = theme.control_hover_bg;
    let plus_active_bg = theme.control_active_bg;
    let icon_hover_fg = theme.text;
    let menu_active_bg = if local_profiles_open {
        theme.control_active_bg
    } else {
        rgba(0x00000000).into()
    };
    let menu_icon_fg = if local_profiles_open {
        theme.accent
    } else {
        theme.tab_inactive_text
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
    let tab_inactive_text = theme.tab_inactive_text;
    let comp_copy = theme.components;
    let motion_copy = *view.motion;
    let new_tab_tip = view.msg(WorkbenchKey::TooltipNewLocalTab);
    let profile_menu_tip = view.msg(WorkbenchKey::TooltipTerminalProfiles);
    let new_tab_w = cm.titlebar_new_tab_w;
    let chevron_w = cm.titlebar_chevron_w;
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
            .border_color(theme.subtle_border)
            .bg(theme.control_bg)
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(with_hover_motion(
                "titlebar-new-tab-hover",
                true,
                view.motion,
                move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), plus_hover_bg, hover_t);
                    let icon_fg = lerp_hsla(tab_inactive_text, icon_hover_fg, hover_t);
                    div()
                        .id("titlebar-new-tab")
                        .w(ui_rem(new_tab_w))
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
                    .child(div().w(px(1.0)).h(ui_rem(14.0)).bg(theme.divider_hairline)),
            )
            .child(with_hover_motion(
                "titlebar-profile-menu-hover",
                true,
                view.motion,
                move |hover_t| {
                    let bg = lerp_hsla(menu_active_bg, plus_hover_bg, hover_t);
                    div()
                        .id("titlebar-profile-menu")
                        .w(ui_rem(chevron_w))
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
    let spacer_min_w = if view.viewport_metrics().is_at_least_design_width(840.0) {
        32.0
    } else {
        16.0
    };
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
            .min_w(ui_rem(spacer_min_w))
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
                    if let TabDragPayload::Pane { pane_id, .. } = payload {
                        spacer_drop_sink(
                            HostAction::BreakPaneToTab {
                                pane_id: *pane_id,
                                target_tab_id: None,
                                place_after: true,
                            },
                            window,
                            cx,
                        );
                    } else if let (Some(provider), Some(&last_tab_id)) =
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
        ui_extensions.render_titlebar_slot_filtered(
            TitlebarSlot::Right,
            view,
            hidden_titlebar_buttons,
            sink,
        )
    };
    bar = bar.child(render_right_toolbar(
        right_items,
        always_on_top,
        quake_visor_active,
        update_badge,
        hidden_titlebar_buttons,
        view,
        sink,
    ));

    // 6. Platform-specific right window controls (Windows Fluent / Linux CSD)
    if !chrome.hide_window_controls {
        bar = bar.child(render_right_platform_controls(
            theme,
            view,
            window_maximized,
            sink,
        ));
    }

    bar.into_any_element()
}

fn render_left_platform_inset(theme: &ResolvedTheme, compact: bool) -> AnyElement {
    if compact {
        return div()
            .id("titlebar-compact-spacer")
            .w(ui_rem(8.0))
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
            .w(ui_rem(NON_MACOS_LEFT_BRAND_INSET))
            .h_full()
            .flex_shrink_0()
            .pl(ui_rem(10.0))
            .pr(ui_rem(8.0))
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
            .px(ui_rem(10.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(7.0))
            .bg(self.bg.alpha(0.94))
            .border_1()
            .border_color(self.border)
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .w(ui_rem(7.0))
                    .h(ui_rem(7.0))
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
                    .px(ui_rem(5.0))
                    .py(ui_rem(1.0))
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
    ui_extensions: &UiExtensionRegistry,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let tab_id = tab.id;
    let tab_num = tab_id.as_u64();
    let is_remote = tab.transport_id != LOCAL_TRANSPORT_ID;

    let mut comp_theme = theme.components;
    comp_theme.elevated = theme.tab_active_bg;
    comp_theme.border_subtle = theme.subtle_border;
    comp_theme.specular_rim = theme.specular_rim;
    comp_theme.control_hover = theme.control_hover_bg;
    comp_theme.text_muted = theme.tab_inactive_text;
    if !view.window_focused {
        comp_theme.text = theme.tab_inactive_text;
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
    .height(view.chrome_metrics().tab_pill_h)
    .motion(*view.motion)
    .on_select(move |window, cx| {
        select_sink(HostAction::SelectTab(tab_id), window, cx);
    })
    .on_close(move |window, cx| {
        close_sink(HostAction::CloseTab(tab_id), window, cx);
    });

    if is_remote || !tab.connection_state.is_connected() {
        pill = pill
            .status_color(status_dot_color(&tab.connection_state, theme))
            .status_pulsing(tab.connection_state.is_connecting_or_reconnecting());
    }

    let badges = ui_extensions.render_tab_badges(tab, view);
    if !badges.is_empty() {
        let mut badge_row = div().flex().items_center().gap(ui_rem(4.0));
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
            let label = payload.display_label().to_string();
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
            match payload {
                TabDragPayload::Tab {
                    source_window_id: src_win,
                    tab_id: dragged_id,
                    ..
                } => {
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
                TabDragPayload::Pane {
                    source_window_id: src_win,
                    pane_id,
                    ..
                } if *src_win == source_window_id => {
                    drop_sink(
                        HostAction::BreakPaneToTab {
                            pane_id: *pane_id,
                            target_tab_id: Some(tab_id),
                            place_after,
                        },
                        window,
                        cx,
                    );
                }
                TabDragPayload::Group { .. } | TabDragPayload::Pane { .. } => {}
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
                .bg(theme.components.border_subtle)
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
    hidden_titlebar_buttons: &[String],
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let chrome = view.chrome_layout;
    let cm = view.chrome_metrics();
    let btn_box = cm.titlebar_btn_box;
    let pill_h = cm.titlebar_pill_h;
    let hover_bg = theme.control_hover_bg;
    let icon_fg = theme.tab_inactive_text;
    let settings_sink = sink.clone();

    #[cfg(target_os = "macos")]
    let trailing_pad = ui_rem(10.0);
    #[cfg(not(target_os = "macos"))]
    let trailing_pad = ui_rem(6.0);

    let mut row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(2.0))
        .pr(trailing_pad)
        .flex_shrink_0();

    // Compact Visual Environment Isolation badge pill (Feature 15) when active session is tagged.
    let wide_viewport = view.viewport_metrics().is_at_least_design_width(840.0);
    let badge_max_w = if wide_viewport { 96.0 } else { 64.0 };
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
                .gap(ui_rem(4.0))
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(
                    div()
                        .w(ui_rem(5.0))
                        .h(ui_rem(5.0))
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
            .gap(ui_rem(2.0))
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
        let badge_max_w = if wide_viewport { 140.0 } else { 96.0 };
        row = row.child(with_hover_motion(
            "titlebar-update-badge-hover",
            true,
            view.motion,
            move |hover_t| {
                let cur_bg = lerp_hsla(badge_bg, badge_hover, hover_t);
                div()
                    .id("titlebar-update-badge")
                    .h(ui_rem(pill_h))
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
                    .gap(ui_rem(4.0))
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
                    .icon_size(ICON_TOOLBAR)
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
                    .icon_size(ICON_TOOLBAR)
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
        let show_new_window = !hidden_titlebar_buttons
            .iter()
            .any(|h| h == CORE_TITLEBAR_BTN_NEW_WINDOW);
        let show_always_on_top = !hidden_titlebar_buttons
            .iter()
            .any(|h| h == CORE_TITLEBAR_BTN_ALWAYS_ON_TOP);
        if show_new_window {
            let new_win_sink = sink.clone();
            row = row.child(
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
                        .icon_size(ICON_TOOLBAR)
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
            );
        }
        if show_always_on_top {
            let pin_sink = sink.clone();
            let pin_tip = if always_on_top {
                view.msg(WorkbenchKey::TooltipUnpinAlwaysOnTop)
            } else {
                view.msg(WorkbenchKey::TooltipAlwaysOnTop)
            };
            row = row.child(
                div()
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(
                        IconButton::new("titlebar-always-on-top", IconName::Pin, &settings_theme)
                            .variant(ButtonVariant::Ghost)
                            .box_size(btn_box)
                            .icon_size(ICON_TOOLBAR)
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
    view: &WorkspaceRenderView<'_>,
    window_maximized: bool,
    sink: &HostActionSink,
) -> AnyElement {
    let min_sink = sink.clone();
    let max_sink = sink.clone();
    let close_sink = sink.clone();
    WindowControls::for_chrome("win-ctrl", theme, view.chrome_layout)
        .window_focused(view.window_focused)
        .window_maximized(window_maximized)
        .motion(*view.motion)
        .minimize_tooltip(view.msg(WorkbenchKey::TooltipMinimize))
        .maximize_tooltip(view.msg(WorkbenchKey::TooltipMaximize))
        .close_tooltip(view.msg(WorkbenchKey::TooltipCloseWindow))
        .on_minimize(move |window, cx| {
            min_sink(HostAction::WindowMinimize, window, cx);
        })
        .on_maximize(move |window, cx| {
            max_sink(HostAction::WindowMaximize, window, cx);
        })
        .on_close(move |window, cx| {
            close_sink(HostAction::WindowClose, window, cx);
        })
        .into_any_element()
}
