//! Root GPUI Focusable and Render implementations for [PawshWorkbench],
//! assembling chrome bars, split/plugin/desktop panes, sidebars, popovers, and modals.

use super::actions::{
    OpenProfile1, OpenProfile2, OpenProfile3, OpenProfile4, OpenProfile5, OpenProfile6,
    OpenProfile7, OpenProfile8, OpenProfile9, SelectTab1, SelectTab2, SelectTab3, SelectTab4,
    SelectTab5, SelectTab6, SelectTab7, SelectTab8, SelectTab9,
};
use super::close_confirm::render_close_confirm_modal;
use super::command_guard::render_command_guard_modal;
use super::config_recovery_banner::{ConfigRecoveryBannerProps, render_config_recovery_banner};
use super::external_ui::{render_external_declarative_drawer, render_external_status_strip};
use super::history_overlay::{
    HistoryOverlayRenderProps, render_clear_history_confirm_modal, render_history_search_overlay,
};
use super::launch_configs_modal::{
    ManageLaunchConfigsRenderProps, SaveLaunchConfigRenderProps, WorkspaceTrustRenderProps,
    render_manage_launch_configs_modal, render_save_launch_config_modal,
    render_workspace_trust_modal,
};
use super::mcp_approval::{McpApprovalRenderProps, render_mcp_approval_modal};
use super::services::resolve_titlebar_update_badge;
use super::side_panel_frame::frame_docked_side_panel;
use super::transfer_modal::{TransferModalRenderProps, render_transfer_progress_modal};
use super::unknown_keys_banner::{UnknownKeysBannerProps, render_unknown_keys_banner};
use super::update_rollback_banner::{
    UpdateRollbackBannerAction, UpdateRollbackBannerCallback, UpdateRollbackBannerProps,
    render_update_rollback_banner,
};
use super::{PawshWorkbench, backdrop_blur, input, titlebar, window_drag, window_modes};
use crate::core_settings::{
    PluginPermissionModalProps, SettingsImportPreviewModalProps, SettingsModalMotion,
    SettingsResetConfirmModalProps, TAB_ABOUT, render_core_settings_modal,
    render_plugin_permission_modal, render_settings_import_preview_modal,
    render_settings_reset_confirm_modal, resolve_active_settings_tab,
};
use crate::desktop_pane::toolbar::{DesktopToolbarProps, render_live_settings_drawer};
use crate::i18n::{AppSettingsKey, WorkbenchKey};
use gpui_kit::{
    AnimationExt, AnyElement, Context, DispatchPhase, Div, ElementId, ElementInputHandler,
    FocusHandle, Focusable, InteractiveElement, IntoElement, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseUpEvent, ParentElement, Render, Stateful, Styled, Window, canvas, div,
    point, px, size,
};
use pawsh_components::{Card, EmptyState, Toast, Tone};
use pawsh_config::KeybindingConflict;
use pawsh_core::{BackdropMode, I18nSnapshot, NoticeLevel, PaneId, SessionId};
use pawsh_motion::{MotionExt, MotionTokens, PrepaintMotionElement, TransitionPreset};
use pawsh_plugin_api::{HostAction, TabDragPayload, TerminalBarDock, WorkspaceHub};
use pawsh_ui::icons::IconName;
use pawsh_ui::ui_rem;
use pawsh_ui::window_chrome::render_client_resize_handles;
use pawsh_ui::{
    I18nUiExt, ModifierCancelReason, PaneOverlayContext, WhenExt, WorkspaceRenderView, rgb_to_hsla,
};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

fn ime_frame_start_probe() -> AnyElement {
    canvas(
        |_, window, cx| pawsh_components::begin_window_ime_caret_frame(window, cx),
        |_, (), _, _| {},
    )
    .absolute()
    .w(px(0.0))
    .h(px(0.0))
    .into_any_element()
}

fn ime_layer_barrier_probe() -> AnyElement {
    canvas(
        |_, window, cx| pawsh_components::clear_window_ime_caret_in_frame(window, cx),
        |_, (), _, _| {},
    )
    .absolute()
    .w(px(0.0))
    .h(px(0.0))
    .into_any_element()
}

fn ime_capture_toggle_probe(enabled: bool) -> AnyElement {
    canvas(
        move |_, window, cx| {
            pawsh_components::set_window_ime_caret_capture_enabled(enabled, window, cx);
        },
        |_, (), _, _| {},
    )
    .absolute()
    .w(px(0.0))
    .h(px(0.0))
    .into_any_element()
}

fn append_modal_layer_with_ime_scope(
    root: Stateful<Div>,
    modal: AnyElement,
    is_exiting: bool,
) -> Stateful<Div> {
    if is_exiting {
        root.child(ime_capture_toggle_probe(false))
            .child(modal)
            .child(ime_capture_toggle_probe(true))
    } else {
        root.child(ime_layer_barrier_probe()).child(modal)
    }
}

impl Focusable for PawshWorkbench {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.layout.focus_handle.clone()
    }
}

impl Render for PawshWorkbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        pawsh_ui::UiScale::new(self.state.config.ui.resolved_ui_scale()).apply_to_window(window);
        if !self.overlays.a11y_window_attached {
            self.overlays.a11y.attach_gpui_window(window);
            self.overlays.a11y_window_attached = true;
        }
        self.ensure_workbench_focus(window, cx);
        self.layout.last_window_bounds = window.bounds();
        self.layout.last_viewport_size = window.viewport_size();
        self.chrome.native_hwnd = window_drag::resolve_window_native_hwnd(window);
        if self.refresh_a11y_active_hint() {
            self.sync_active_terminal_a11y(cx);
        }
        let sink = Self::make_action_sink(cx);
        let search_cb = Self::make_settings_search_callback(cx);
        let term_cb = Self::make_terminal_settings_callback(cx);
        let kb_cb = Self::make_keybindings_settings_callback(cx);
        let plugins_cb = Self::make_plugins_settings_callback(cx);
        let ws_cb = Self::make_workspace_settings_callback(cx);
        let update_cb = Self::make_update_settings_callback(cx);
        let update_snap = self.services.updater.snapshot();
        let reduce_motion = cx.reduce_motion();

        // Advance presence & page-transition controllers for this frame (0 frames when settled or Off).
        let settings_progress =
            self.overlays
                .settings_motion
                .tick_with_cx(window, cx, &self.chrome.motion, true);
        let settings_phase = self.overlays.settings_motion.phase();
        let close_confirm_progress =
            self.overlays
                .close_confirm_motion
                .tick_with_cx(window, cx, &self.chrome.motion, true);
        let close_confirm_phase = self.overlays.close_confirm_motion.phase();
        let command_guard_progress =
            self.overlays
                .command_guard_motion
                .tick_with_cx(window, cx, &self.chrome.motion, true);
        let command_guard_phase = self.overlays.command_guard_motion.phase();
        let mcp_approval_progress =
            self.overlays
                .mcp_approval_motion
                .tick_with_cx(window, cx, &self.chrome.motion, true);
        let mcp_approval_phase = self.overlays.mcp_approval_motion.phase();
        let plugin_permission_progress = self.overlays.plugin_permission_motion.tick_with_cx(
            window,
            cx,
            &self.chrome.motion,
            true,
        );
        let plugin_permission_phase = self.overlays.plugin_permission_motion.phase();
        let transfer_modal_progress =
            self.overlays
                .transfer_modal_motion
                .tick_with_cx(window, cx, &self.chrome.motion, true);
        let transfer_modal_phase = self.overlays.transfer_modal_motion.phase();
        let history_overlay_progress = self.overlays.history_overlay_motion.tick_with_cx(
            window,
            cx,
            &self.chrome.motion,
            true,
        );
        let history_overlay_phase = self.overlays.history_overlay_motion.phase();
        let clear_history_progress = self.overlays.clear_history_confirm_motion.tick_with_cx(
            window,
            cx,
            &self.chrome.motion,
            true,
        );
        let clear_history_phase = self.overlays.clear_history_confirm_motion.phase();
        let save_launch_progress = self.overlays.save_launch_config_motion.tick_with_cx(
            window,
            cx,
            &self.chrome.motion,
            true,
        );
        let save_launch_phase = self.overlays.save_launch_config_motion.phase();
        let workspace_trust_progress = self.overlays.workspace_trust_motion.tick_with_cx(
            window,
            cx,
            &self.chrome.motion,
            true,
        );
        let workspace_trust_phase = self.overlays.workspace_trust_motion.phase();
        let manage_launch_progress = self.overlays.manage_launch_configs_motion.tick_with_cx(
            window,
            cx,
            &self.chrome.motion,
            true,
        );
        let manage_launch_phase = self.overlays.manage_launch_configs_motion.phase();
        if self.state.settings_open {
            self.state.terminal_ui.history_entry_count = self.services.history_service.cached_len();
        }
        let popover_progress =
            self.overlays
                .popover_slot
                .tick_with_cx(window, cx, &self.chrome.motion);
        let overlay_progress =
            self.overlays
                .overlay_slot
                .tick_with_cx(window, cx, &self.chrome.motion);
        let notice_progress = self
            .chrome
            .notice_slot
            .tick_with_cx(window, cx, &self.chrome.motion);

        // Advance smooth-scroll on animating visible panes BEFORE building overlays or
        // WorkspaceRenderView so Command Blocks, Minimap, and TerminalCanvas read the exact
        // same frame snapshot & sub-pixel offset (0-frame lag).
        let has_pane_overlays = self.services.ui_extensions.has_pane_overlays();
        let has_custom_scrollbar = self.services.ui_extensions.has_pane_scrollbar();
        if has_pane_overlays || has_custom_scrollbar {
            let active_leaf_panes: Vec<PaneId> =
                self.state.active_tab_ref().map_or_default(|tab| {
                    tab.terminal_leaves()
                        .into_iter()
                        .map(|(pid, _)| pid)
                        .collect()
                });
            for pid in active_leaf_panes {
                if let Some(pane_entity) = self.sessions.pane_views.get(&pid).cloned()
                    && pane_entity.read(cx).is_scroll_animating()
                {
                    pane_entity.update(cx, |p, cx| {
                        let _ = p.advance_scroll_for_frame(window, cx);
                    });
                }
            }
        }

        // Build lightweight read-only workspace view once per workbench chrome render,
        // reusing cached i18n snapshot, tab/session summaries, and keybinding conflicts.
        self.refresh_i18n_snapshot();
        self.ensure_active_session_cached();
        self.ensure_workspace_summaries_cached();
        self.sync_external_terminal_bridge_snapshot();
        let active_cursor = self.build_active_cursor_context(cx);
        let active_env_style = self.resolve_active_env_style();
        let active_settings_tab = resolve_active_settings_tab(
            &self.state.active_settings_tab,
            &self.services.ui_extensions,
        )
        .to_string();
        let active_settings_sub_section = self
            .state
            .settings_search_ui
            .active_sub_section_for_tab(&active_settings_tab)
            .map(|sub| sub.slug().to_string());
        let settings_highlight_anchor = self
            .state
            .settings_search_ui
            .highlighted_target
            .as_ref()
            .filter(|h| h.tab_id == active_settings_tab)
            .map(|h| h.anchor_id.clone());

        if settings_phase.is_mounted() {
            if self.overlays.settings_page_transition.current().as_str()
                != active_settings_tab.as_str()
            {
                self.overlays
                    .settings_page_transition
                    .snap_to(active_settings_tab.clone());
            }
            self.overlays
                .settings_page_transition
                .tick_with_cx(window, cx, &self.chrome.motion);
        }

        let local_split_anim = if let Some(preview) = self.layout.split_drop_preview {
            let geom = window_drag::compute_split_preview_rects(preview.pane_rect, preview.side);
            let (card, op) =
                self.layout
                    .split_drop_motion
                    .tick(geom.card, &self.chrome.motion, window, cx);
            let dragged_title = self
                .layout
                .active_tab_drag
                .as_ref()
                .map(|s| s.payload.display_label().to_string());
            Some((preview.pane_rect, preview.side, card, op, dragged_title))
        } else {
            self.layout.split_drop_motion.reset();
            None
        };

        let i18n: &Arc<I18nSnapshot> = &self.chrome.cached_i18n;
        let view = WorkspaceRenderView {
            window_id: self.state.window_id,
            theme: &self.chrome.theme,
            motion: &self.chrome.motion,
            i18n,
            system_tone: self.chrome.system_tone,
            system_accent: self.chrome.system_accent,
            terminal_settings: &self.state.config.terminal,
            active_sessions_display: self.state.config.ui.active_sessions_display,
            chrome_layout: self.current_chrome_layout(),
            tabs: &self.chrome.cached_tab_summaries,
            active_tab: self.state.active_tab,
            active_pane: self.state.active_pane_and_session().map(|(pid, _)| pid),
            active_session: self.chrome.cached_active_session.as_ref(),
            active_cursor: active_cursor.as_ref(),
            active_env_style: active_env_style.as_ref(),
            all_sessions: &self.chrome.cached_all_sessions,
            zoomed_pane: self.state.zoomed_pane,
            font_zoom_percent: self.state.font_zoom_percent(),
            window_focused: window.is_window_active(),
            viewport_size: window.viewport_size(),
            active_overlay: self.state.active_overlay.as_ref(),
            active_popover: self.state.active_popover.as_ref(),
            settings_open: self.state.settings_open,
            active_settings_tab: Some(active_settings_tab.as_str()),
            active_settings_sub_section: active_settings_sub_section.as_deref(),
            settings_highlight_anchor: settings_highlight_anchor.as_deref(),
            mcp_server_enabled: self.state.workspace_ui.mcp_server_enabled,
            reduce_motion,
            commands: self.services.plugin_host.commands(),
            quick_connect: self.services.plugin_host.quick_connect_providers(),
            plugin_descriptors: &self.chrome.cached_plugin_descriptors,
            services: self.services.plugin_host.services(),
        };

        // 1. Core Titlebar (38px normal / 30px compact) + Plugin Slots + Environment Isolation tint/badge
        let chrome_layout = self.current_chrome_layout();
        let local_profiles_open = self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES);
        let titlebar_update_badge =
            resolve_titlebar_update_badge(&update_snap, &self.state.config.update);
        let titlebar = if chrome_layout.show_tab_bar {
            Some(titlebar::render_core_titlebar_with_drag(
                &view,
                &mut self.services.ui_extensions,
                window,
                local_profiles_open,
                window.is_maximized(),
                self.state.always_on_top,
                self.chrome.quake_controller.visor_active,
                &self.state.tab_progress,
                titlebar_update_badge.as_ref(),
                self.layout.core_tab_drag_indicator,
                &self.state.config.ui.hidden_titlebar_buttons,
                &sink,
            ))
        } else {
            self.services
                .workspace_hub
                .update_window_tab_slots(self.state.window_id, Vec::new());
            None
        };

        // 2. Active Plugin Left & Right Docked Side Panels (routed via per-plugin Left/Right dock config;
        //    0 work when none active or hidden in Quake mode) + External Declarative Drawer
        let (sidebars, right_drawers) = if chrome_layout.hide_sidebars {
            (Vec::new(), Vec::new())
        } else {
            self.services
                .ui_extensions
                .render_docked_side_panels_detailed(&view, window, &sink)
        };
        let external_drawer_el = (!chrome_layout.hide_sidebars)
            .then(|| {
                self.overlays.external_drawer.as_ref().map(|ext_drawer| {
                    let ext_cb = Self::make_external_panel_callback(cx);
                    let drawer_w = view
                        .viewport_metrics()
                        .clamp_width_px(340.0, 240.0, 420.0, 24.0);
                    render_external_declarative_drawer(
                        ext_drawer,
                        f32::from(drawer_w),
                        i18n,
                        &self.chrome.theme,
                        self.chrome.motion,
                        &ext_cb,
                    )
                })
            })
            .flatten();
        let has_right_drawer = !right_drawers.is_empty() || external_drawer_el.is_some();
        let drawer_animating = sidebars.iter().any(|s| s.output.is_animating)
            || right_drawers.iter().any(|d| d.output.is_animating);
        if drawer_animating != self.layout.last_drawer_animating {
            self.layout.last_drawer_animating = drawer_animating;
            for pane in self.sessions.pane_views.values() {
                pane.update(cx, |p, cx| p.set_sidebar_animating(drawer_animating, cx));
            }
        }

        // 3. Top & Bottom Terminal Accessory Bars (e.g. Telemetry, Multi-Window Broadcast, External Status)
        let (top_terminal_bars, mut bottom_terminal_bars) = if chrome_layout.hide_accessory_bars {
            (Vec::new(), Vec::new())
        } else {
            (
                self.services
                    .ui_extensions
                    .render_terminal_bar(TerminalBarDock::Top, &view, &sink),
                self.services.ui_extensions.render_terminal_bar(
                    TerminalBarDock::Bottom,
                    &view,
                    &sink,
                ),
            )
        };
        if !chrome_layout.hide_accessory_bars {
            let ext_status = self.collect_external_status_items_for_render();
            if let Some(strip) = render_external_status_strip(
                &ext_status,
                &self.chrome.theme,
                self.chrome.motion,
                &sink,
            ) {
                bottom_terminal_bars.push(strip);
            }
        }

        // 4. Workspace Content Area: Plugin View Tab OR Terminal Layout with Per-Pane Overlays & Minimap
        let padding = self.chrome.theme.surface_style.terminal_padding;
        let term_bg = self.chrome.theme.term_bg;

        // Pre-build decorated leaf elements for the active tab before `render_workspace_layout`
        // so `render_pane_scrollbar(&mut self, ...)` can borrow `&mut self.services.ui_extensions` cleanly.
        let scrollbar_visual_inset = if has_custom_scrollbar {
            self.services.ui_extensions.pane_scrollbar_visual_width_px()
        } else {
            0.0
        };
        let mut prebuilt_leaves: HashMap<PaneId, AnyElement> = HashMap::new();
        let mut has_desktop_settings_drawer = false;
        if let Some(active_tab) = self.state.active_tab_ref()
            && active_tab.plugin_view.is_none()
        {
            let focused_pane = active_tab.focused_pane;
            for (pane_id, session_id) in active_tab.terminal_leaves() {
                if let Some(desktop_entity) = self.sessions.desktop_pane_views.get(&pane_id) {
                    let drawer_open = desktop_entity.read(cx).is_settings_drawer_open();
                    if !drawer_open {
                        prebuilt_leaves.insert(pane_id, desktop_entity.clone().into_any_element());
                        continue;
                    }
                    has_desktop_settings_drawer = true;
                    let (target, conn_state, live, caps, telemetry, fb_dims, tb_collapsed) = {
                        let d = desktop_entity.read(cx);
                        (
                            d.target().clone(),
                            d.connection_state().clone(),
                            d.live_settings().clone(),
                            d.capabilities(),
                            d.telemetry(),
                            d.framebuffer_dimensions(),
                            d.is_toolbar_collapsed(),
                        )
                    };
                    let protocol_controls =
                        self.services.ui_extensions.render_desktop_session_controls(
                            session_id, &target, &live, &telemetry, &view, &sink,
                        );
                    let drawer_props = DesktopToolbarProps {
                        session_id,
                        target: &target,
                        state: &conn_state,
                        live: &live,
                        caps,
                        telemetry: &telemetry,
                        fb_dims,
                        toolbar_collapsed: tb_collapsed,
                        settings_open: true,
                        special_keys_open: false,
                        theme: &self.chrome.theme,
                        motion: self.chrome.motion,
                        i18n: &self.chrome.cached_i18n,
                    };
                    let weak_desktop = desktop_entity.downgrade();
                    let drawer_el = render_live_settings_drawer(
                        &drawer_props,
                        protocol_controls,
                        &sink,
                        move |_, cx| {
                            let _ = weak_desktop
                                .update(cx, |p, cx| p.set_settings_drawer_open(false, cx));
                        },
                    );
                    let wrapped = div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .child(desktop_entity.clone())
                        .child(drawer_el)
                        .into_any_element();
                    prebuilt_leaves.insert(pane_id, wrapped);
                    continue;
                }
                let Some(pane_entity) = self.sessions.pane_views.get(&pane_id).cloned() else {
                    continue;
                };
                let pane_context_menu = if pane_entity.read(cx).has_visible_context_menu() {
                    pane_entity.update(cx, |pane, cx| pane.render_hosted_context_menu(window, cx))
                } else {
                    None
                };
                if !has_pane_overlays && !has_custom_scrollbar && pane_context_menu.is_none() {
                    prebuilt_leaves.insert(pane_id, pane_entity.into_any_element());
                    continue;
                }

                let pane_ref = pane_entity.read(cx);
                let snap = pane_ref.snapshot().clone();
                let bounds = pane_ref.bounds();
                let cursor_rect = pane_ref.cursor_rect();
                let metrics = pane_ref.cell_metrics();
                let scroll_offset_y = pane_ref.scroll_offset_y();
                let scroll_pos_lines = pane_ref.scroll_pos_lines();
                let is_file_drag_over = pane_ref.is_file_drag_over();
                let focused = pane_id == focused_pane;

                let (overlays, custom_scrollbar) = if let Some(meta) =
                    self.state.sessions.get(&session_id)
                {
                    let pane_env = self
                        .services
                        .ui_extensions
                        .resolve_environment_style_for_session(session_id, &meta.target)
                        .map(|s| s.clamped());
                    let overlay_ctx = PaneOverlayContext {
                        pane_id,
                        session_id,
                        target: &meta.target,
                        pane_bounds: bounds,
                        cursor_rect,
                        cell_width: metrics.cell_width,
                        line_height: metrics.line_height,
                        padding,
                        scroll_offset_y,
                        display_offset: snap.display_offset,
                        history_size: snap.history_size,
                        rows: snap.size.rows as usize,
                        abs_top_line: snap.abs_top_line,
                        scroll_pos_lines,
                        scrollbar_inset_px: scrollbar_visual_inset,
                        visible_blocks: &snap.visible_blocks,
                        is_focused: focused,
                        is_file_drag_over,
                        active_env_style: pane_env.as_ref(),
                    };
                    let ov = if has_pane_overlays {
                        self.services
                            .ui_extensions
                            .render_pane_overlay(&overlay_ctx, &view, &sink)
                    } else {
                        Vec::new()
                    };
                    let sb = if has_custom_scrollbar {
                        self.services.ui_extensions.render_pane_scrollbar(
                            &overlay_ctx,
                            &view,
                            window,
                            &sink,
                        )
                    } else {
                        None
                    };
                    (ov, sb)
                } else {
                    (Vec::new(), None)
                };

                let el = if overlays.is_empty()
                    && custom_scrollbar.is_none()
                    && pane_context_menu.is_none()
                {
                    pane_entity.into_any_element()
                } else {
                    // Paint custom scrollbar/minimap rail BEFORE pane overlays (matching Standard
                    // scrollbar mode where the scrollbar lives inside `pane_entity` below overlays)
                    // so perimeter borders, highlight frames, drop zones, and popups are never
                    // covered or dimmed by the minimap backdrop.
                    let mut wrapper = div()
                        .size_full()
                        .relative()
                        .overflow_hidden()
                        .child(pane_entity);
                    if let Some(sb) = custom_scrollbar {
                        wrapper = wrapper.child(sb);
                    }
                    wrapper = wrapper.children(overlays);
                    if let Some(ctx_menu) = pane_context_menu {
                        wrapper = wrapper.child(ctx_menu);
                    }
                    wrapper.into_any_element()
                };
                prebuilt_leaves.insert(pane_id, el);
            }
        }

        let ui_ext_ref = &self.services.ui_extensions;
        let mut render_leaf_with_overlays =
            |pane_id: PaneId, _session_id: SessionId, _focused: bool| -> AnyElement {
                prebuilt_leaves
                    .remove(&pane_id)
                    .unwrap_or_else(|| div().size_full().bg(term_bg).into_any_element())
            };

        let workspace_area: AnyElement = if let Some(active_tab) = self.state.active_tab_ref() {
            if let Some(pv) = &active_tab.plugin_view {
                self.services
                    .workspace_hub
                    .update_window_pane_slots(self.state.window_id, Vec::new());
                let active_tab_id = active_tab.id;
                let close_tab_sink = sink.clone();
                let plugin_el = ui_ext_ref
                    .render_workspace_view_for_plugin(
                        &pv.plugin_id,
                        &pv.view_id,
                        pv.bound_session,
                        &view,
                        &sink,
                    )
                    .unwrap_or_else(|| {
                        div()
                            .size_full()
                            .bg(self.chrome.theme.window_bg)
                            .p(px(24.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div().w_full().max_w(ui_rem(360.0)).child(
                                    Card::new(&self.chrome.theme.components)
                                        .padding(16.0)
                                        .motion(self.chrome.motion)
                                        .child(
                                            EmptyState::new(
                                                i18n.msg_shared(
                                                    WorkbenchKey::PluginViewUnavailable,
                                                ),
                                                &self.chrome.theme.components,
                                            )
                                            .icon(IconName::Puzzle)
                                            .motion(self.chrome.motion)
                                            .action(
                                                i18n.msg_shared(WorkbenchKey::TooltipCloseTab),
                                                move |window, cx| {
                                                    close_tab_sink(
                                                        HostAction::CloseTab(active_tab_id),
                                                        window,
                                                        cx,
                                                    );
                                                },
                                            ),
                                        ),
                                ),
                            )
                            .into_any_element()
                    });
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(plugin_el)
                    .motion_enter(
                        ElementId::from(("plugin-tab-reveal", active_tab.id.as_u64())),
                        &self.chrome.motion,
                        TransitionPreset::Fade,
                    )
            } else {
                let layout_el = ui_ext_ref.render_workspace_layout(
                    &active_tab.layout,
                    active_tab.focused_pane,
                    &view,
                    &sink,
                    &mut render_leaf_with_overlays,
                );

                if let Some(el) = layout_el {
                    el
                } else {
                    self.services
                        .workspace_hub
                        .update_window_pane_slots(self.state.window_id, Vec::new());
                    if let Some(sid) = active_tab.layout.session_for_pane(active_tab.focused_pane) {
                        div()
                            .size_full()
                            .flex_1()
                            .min_w(px(0.0))
                            .min_h(px(0.0))
                            .flex()
                            .flex_col()
                            .child(render_leaf_with_overlays(
                                active_tab.focused_pane,
                                sid,
                                true,
                            ))
                            .into_any_element()
                    } else {
                        div()
                            .size_full()
                            .bg(self.chrome.theme.term_bg)
                            .into_any_element()
                    }
                }
            }
        } else {
            self.services
                .workspace_hub
                .update_window_pane_slots(self.state.window_id, Vec::new());
            div()
                .size_full()
                .bg(self.chrome.theme.term_bg)
                .into_any_element()
        };

        // 5. Core Preferences Floating Centered Modal (presence-driven enter & click-through exit!)
        let keybinding_conflicts: &[KeybindingConflict] = if settings_phase.is_mounted() {
            &self.services.cached_keybinding_conflicts
        } else {
            &[]
        };
        let bundle_cb = Self::make_settings_bundle_callback(cx);
        let keyboard_focused_a11y_node = window
            .last_input_was_keyboard()
            .then_some(self.overlays.a11y.focus_manager().focused())
            .flatten();
        self.state.settings_search_ui.focused_a11y_node = keyboard_focused_a11y_node;
        if let Some(editor) = self.overlays.profile_editor.as_mut() {
            editor.focused_a11y_node = keyboard_focused_a11y_node;
        }
        let settings_modal = settings_phase.is_mounted().then(|| {
            let modal_motion = SettingsModalMotion {
                presence_phase: settings_phase,
                presence_progress: settings_progress,
                page_transition: &self.overlays.settings_page_transition,
            };
            render_core_settings_modal(
                &active_settings_tab,
                &modal_motion,
                &self.state.settings_search_ui,
                &self.state.terminal_ui,
                &self.state.keybindings_ui,
                &self.state.plugins_ui,
                &self.state.workspace_ui,
                &self.overlays.settings_bundle_ui,
                self.layout.last_normal_window_size,
                &self.state.config.keybindings,
                keybinding_conflicts,
                &self.state.config.workspace,
                &self.state.config.window,
                &self.state.config.ui,
                &self.state.config.logging,
                &self.services.log_runtime.log_dir(),
                &self.state.local_profiles,
                &update_snap,
                &self.state.config.update,
                &view,
                &self.services.ui_extensions,
                &sink,
                &search_cb,
                &term_cb,
                &kb_cb,
                &plugins_cb,
                &ws_cb,
                &update_cb,
                &bundle_cb,
            )
        });

        // 6. Optional Bottom Status Bar (completely omitted when `pawsh.status_bar` is disabled!)
        let bottom_bar = self.services.ui_extensions.render_bottom_bar(&view, &sink);

        // Publish downsampled blurred workspace snapshot before painting floating modals/popovers/toasts.
        let has_pane_context_menu = self
            .sessions
            .pane_views
            .values()
            .any(|p| p.read(cx).has_context_menu());
        let has_visible_pane_context_menu = self
            .sessions
            .pane_views
            .values()
            .any(|p| p.read(cx).has_visible_context_menu());
        let has_active_overlay = settings_phase.is_mounted()
            || self.overlays.profile_editor.is_some()
            || self.overlays.popover_slot.rendered().is_some()
            || self.overlays.overlay_slot.rendered().is_some()
            || close_confirm_phase.is_mounted()
            || (command_guard_phase.is_mounted() && self.overlays.command_guard_pending.is_some())
            || (mcp_approval_phase.is_mounted() && self.overlays.mcp_approval_pending.is_some())
            || (plugin_permission_phase.is_mounted()
                && self.state.plugins_ui.browser.pending_approval.is_some())
            || (transfer_modal_phase.is_mounted() && self.sessions.active_transfer.is_some())
            || (history_overlay_phase.is_mounted() && self.overlays.history_overlay.is_some())
            || clear_history_phase.is_mounted()
            || self.overlays.settings_bundle_ui.has_blocking_modal()
            || (save_launch_phase.is_mounted() && self.overlays.save_launch_config_modal.is_some())
            || (workspace_trust_phase.is_mounted()
                && self.overlays.workspace_trust_modal.is_some())
            || (manage_launch_phase.is_mounted() && self.overlays.manage_launch_configs_open)
            || self.chrome.notice_slot.rendered().is_some()
            || update_snap
                .should_show_toast(&self.state.config.update)
                .is_some()
            || has_visible_pane_context_menu
            || has_desktop_settings_drawer;
        let backdrop_tier = pawsh_ui::BackdropQualityTier::from_policy(
            &self.chrome.motion,
            self.chrome.theme.palette.high_contrast,
        );
        backdrop_blur::sync_window_backdrop_blur(
            &mut self.chrome.backdrop_blur_cache,
            &self.chrome.theme,
            self.state.active_tab_ref(),
            &self.sessions.pane_views,
            !sidebars.is_empty(),
            has_right_drawer,
            bottom_bar.is_some(),
            chrome_layout,
            backdrop_tier,
            has_active_overlay,
            window,
            cx,
        );

        let has_interactive_overlay = (settings_phase.is_mounted() && !settings_phase.is_exiting())
            || self.overlays.profile_editor.is_some()
            || (self.overlays.popover_slot.rendered().is_some()
                && !self.overlays.popover_slot.is_exiting())
            || (self.overlays.overlay_slot.rendered().is_some()
                && !self.overlays.overlay_slot.is_exiting())
            || (close_confirm_phase.is_mounted() && !close_confirm_phase.is_exiting())
            || (command_guard_phase.is_mounted()
                && !command_guard_phase.is_exiting()
                && self.overlays.command_guard_pending.is_some())
            || (mcp_approval_phase.is_mounted()
                && !mcp_approval_phase.is_exiting()
                && self.overlays.mcp_approval_pending.is_some())
            || (plugin_permission_phase.is_mounted()
                && !plugin_permission_phase.is_exiting()
                && self.state.plugins_ui.browser.pending_approval.is_some())
            || (transfer_modal_phase.is_mounted()
                && !transfer_modal_phase.is_exiting()
                && self.sessions.active_transfer.is_some())
            || (history_overlay_phase.is_mounted()
                && !history_overlay_phase.is_exiting()
                && self.overlays.history_overlay.is_some())
            || (clear_history_phase.is_mounted() && !clear_history_phase.is_exiting())
            || self.overlays.settings_bundle_ui.has_blocking_modal()
            || (save_launch_phase.is_mounted()
                && !save_launch_phase.is_exiting()
                && self.overlays.save_launch_config_modal.is_some())
            || (workspace_trust_phase.is_mounted()
                && !workspace_trust_phase.is_exiting()
                && self.overlays.workspace_trust_modal.is_some())
            || (manage_launch_phase.is_mounted()
                && !manage_launch_phase.is_exiting()
                && self.overlays.manage_launch_configs_open)
            || has_pane_context_menu;
        if has_interactive_overlay != self.overlays.last_has_interactive_overlay {
            self.overlays.last_has_interactive_overlay = has_interactive_overlay;
            let hwnd = self.chrome.native_hwnd;
            window.defer(cx, move |window, _cx| {
                window_modes::refresh_native_cursor_if_hovered(hwnd, window);
            });
        }

        // 7. Floating Popover & Modal Overlays via PresenceSlot (smooth click-through exits!)
        let popover_phase = self.overlays.popover_slot.phase();
        let popover_exiting = self.overlays.popover_slot.is_exiting();
        let popover_el = self
            .overlays
            .popover_slot
            .rendered()
            .and_then(|rendered_id| {
                if rendered_id.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES {
                    let active_local_cwd = self.active_local_working_dir(cx);
                    Some(titlebar::render_local_profiles_popover(
                        &self.state.local_profiles,
                        self.state.effective_default_profile_id(),
                        &self.state.recent_workspaces,
                        &self.state.popover_working_dir,
                        active_local_cwd.as_deref(),
                        (popover_phase, popover_progress),
                        &view,
                        &sink,
                    ))
                } else {
                    self.services
                        .ui_extensions
                        .render_overlay(rendered_id, &view, &sink)
                        .map(|el| {
                            if popover_exiting {
                                let p = popover_progress.clamp(0.0, 1.0);
                                let exit_dy = if self.chrome.motion.should_animate_overlay()
                                    && self.chrome.motion.page_slide_motion
                                {
                                    MotionTokens::DEFAULT.slide_sm * (1.0 - p)
                                } else {
                                    0.0
                                };
                                PrepaintMotionElement::new(
                                    div().absolute().inset_0().opacity(p).child(el),
                                    point(px(0.0), px(exit_dy)),
                                    false,
                                )
                                .into_any_element()
                            } else {
                                el
                            }
                        })
                }
            });

        let overlay_exiting = self.overlays.overlay_slot.is_exiting();
        let overlay_el = self
            .overlays
            .overlay_slot
            .rendered()
            .and_then(|rendered_id| {
                self.services
                    .ui_extensions
                    .render_overlay(rendered_id, &view, &sink)
                    .map(|el| {
                        if overlay_exiting {
                            let p = overlay_progress.clamp(0.0, 1.0);
                            let exit_dy = if self.chrome.motion.should_animate_overlay()
                                && self.chrome.motion.page_slide_motion
                            {
                                MotionTokens::DEFAULT.slide_sm * (1.0 - p)
                            } else {
                                0.0
                            };
                            PrepaintMotionElement::new(
                                div().absolute().inset_0().opacity(p).child(el),
                                point(px(0.0), px(exit_dy)),
                                false,
                            )
                            .into_any_element()
                        } else {
                            el
                        }
                    })
            });

        let focused_a11y_node = self.overlays.a11y.focus_manager().focused();

        let config_recovery_banner = self.chrome.config_recovery.as_ref().map(|recovery| {
            let cb = Self::make_config_recovery_callback(cx);
            let props = ConfigRecoveryBannerProps {
                recovery,
                busy: self.chrome.config_recovery_busy,
                focused_a11y_node,
                i18n,
                theme: &self.chrome.theme,
                motion: self.chrome.motion,
            };
            render_config_recovery_banner(&props, &cb)
        });
        let update_rollback_banner = update_snap.rollback_notice.as_ref().map(|notice| {
            let weak_wb = cx.weak_entity();
            let releases_url = update_snap.releases_url.clone();
            let cb: UpdateRollbackBannerCallback = Rc::new(move |action, _window, cx| {
                let _ = weak_wb.update(cx, |wb, cx| match action {
                    UpdateRollbackBannerAction::OpenReleases => {
                        wb.services.updater.open_release_url(&releases_url);
                    }
                    UpdateRollbackBannerAction::Dismiss => {
                        wb.services.updater.dismiss_rollback_notice();
                        wb.sync_update_rollback_a11y();
                        cx.notify();
                    }
                });
            });
            let props = UpdateRollbackBannerProps {
                notice,
                focused_a11y_node,
                i18n,
                theme: &self.chrome.theme,
                motion: self.chrome.motion,
            };
            render_update_rollback_banner(&props, &cb)
        });
        let unknown_keys_banner = self.should_show_unknown_keys_banner().then(|| {
            let cb = Self::make_unknown_keys_banner_callback(cx);
            let cfg_path = self.state.config_store.config_path();
            let props = UnknownKeysBannerProps {
                report: &self.chrome.config_load_report,
                config_path: &cfg_path,
                focused_a11y_node,
                i18n,
                theme: &self.chrome.theme,
                motion: self.chrome.motion,
            };
            render_unknown_keys_banner(&props, &cb)
        });
        let settings_import_preview_modal = self
            .overlays
            .settings_bundle_ui
            .import_preview
            .as_ref()
            .map(|preview| {
                let props = SettingsImportPreviewModalProps {
                    preview,
                    busy: self.overlays.settings_bundle_ui.busy,
                    focused_a11y_node,
                    viewport_metrics: view.viewport_metrics(),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_settings_import_preview_modal(&props, &bundle_cb)
            });
        let settings_reset_confirm_modal = self
            .overlays
            .settings_bundle_ui
            .reset_confirm_open
            .then(|| {
                let cfg_path = self.state.config_store.config_path();
                let props = SettingsResetConfirmModalProps {
                    config_path: &cfg_path,
                    busy: self.overlays.settings_bundle_ui.busy,
                    focused_a11y_node,
                    viewport_metrics: view.viewport_metrics(),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_settings_reset_confirm_modal(&props, &bundle_cb)
            });
        // Match CSS `:focus-visible` for button/checkbox confirmation dialogs so opening the modal
        // via mouse click does not immediately draw a keyboard focus ring on the first control.
        let close_confirm_focused_node = window
            .last_input_was_keyboard()
            .then_some(focused_a11y_node)
            .flatten();

        let close_confirm_modal = close_confirm_phase.is_mounted().then(|| {
            let active_sessions = self.collect_sessions_for_close_confirm(
                self.overlays.close_confirm_intent,
                window.window_handle(),
                cx,
            );
            let cb = Self::make_close_confirm_callback(cx);
            render_close_confirm_modal(
                self.overlays.close_confirm_intent,
                &active_sessions,
                self.overlays.close_confirm_remember,
                close_confirm_focused_node,
                (close_confirm_phase, close_confirm_progress),
                i18n,
                &self.chrome.theme,
                self.chrome.motion,
                &cb,
            )
        });

        let profile_editor_modal = self.overlays.profile_editor.as_ref().map(|editor| {
            let weak_pe = cx.weak_entity();
            let cb: crate::core_settings::CoreProfileEditorCallback =
                Rc::new(move |action, window, cx| {
                    let _ = weak_pe.update(cx, |wb, cx| {
                        wb.handle_profile_editor_action(action, window, cx);
                    });
                });
            let props = crate::core_settings::LocalProfileEditorModalProps {
                editor,
                global_theme: &self.chrome.theme,
                global_terminal: &self.state.config.terminal,
                services: self.services.plugin_host.services(),
                i18n,
                motion: self.chrome.motion,
            };
            crate::core_settings::render_local_profile_editor_modal(&props, &cb)
        });

        let command_guard_modal = self
            .overlays
            .command_guard_pending
            .as_ref()
            .filter(|_| command_guard_phase.is_mounted())
            .map(|pending| {
                let cb = Self::make_command_guard_callback(cx);
                render_command_guard_modal(
                    pending,
                    focused_a11y_node,
                    (command_guard_phase, command_guard_progress),
                    i18n,
                    &self.chrome.theme,
                    self.chrome.motion,
                    &cb,
                )
            });

        let mcp_approval_modal = self
            .overlays
            .mcp_approval_pending
            .as_ref()
            .filter(|_| mcp_approval_phase.is_mounted())
            .map(|pending| {
                let cb = Self::make_mcp_approval_callback(cx);
                let props = McpApprovalRenderProps {
                    pending,
                    focused_a11y_node: close_confirm_focused_node,
                    presence: (mcp_approval_phase, mcp_approval_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_mcp_approval_modal(&props, &cb)
            });

        let plugin_permission_modal = self
            .state
            .plugins_ui
            .browser
            .pending_approval
            .as_ref()
            .filter(|_| plugin_permission_phase.is_mounted())
            .map(|pending| {
                let props = PluginPermissionModalProps {
                    pending,
                    focused_a11y_node: close_confirm_focused_node,
                    presence: (plugin_permission_phase, plugin_permission_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_plugin_permission_modal(&props, &plugins_cb)
            });

        let transfer_progress_modal = self
            .sessions
            .active_transfer
            .as_ref()
            .filter(|_| transfer_modal_phase.is_mounted())
            .map(|transfer| {
                let cb = Self::make_transfer_modal_callback(cx);
                let props = TransferModalRenderProps {
                    transfer,
                    focused_a11y_node: close_confirm_focused_node,
                    presence: (transfer_modal_phase, transfer_modal_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_transfer_progress_modal(&props, &cb)
            });

        let history_search_modal = self
            .overlays
            .history_overlay
            .as_ref()
            .filter(|_| history_overlay_phase.is_mounted())
            .map(|overlay| {
                let cb = Self::make_history_overlay_callback(cx);
                let props = HistoryOverlayRenderProps {
                    state: overlay,
                    focused_a11y_node,
                    viewport_size: window.viewport_size(),
                    presence: (history_overlay_phase, history_overlay_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_history_search_overlay(&props, &cb)
            });

        let clear_history_modal = clear_history_phase.is_mounted().then(|| {
            let cb = Self::make_clear_history_confirm_callback(cx);
            render_clear_history_confirm_modal(
                focused_a11y_node,
                (clear_history_phase, clear_history_progress),
                i18n,
                &self.chrome.theme,
                self.chrome.motion,
                &cb,
            )
        });

        let save_launch_config_modal = self
            .overlays
            .save_launch_config_modal
            .as_ref()
            .filter(|_| save_launch_phase.is_mounted())
            .map(|modal_state| {
                let cb = Self::make_save_launch_config_callback(cx);
                let props = SaveLaunchConfigRenderProps {
                    state: modal_state,
                    focused_a11y_node,
                    presence: (save_launch_phase, save_launch_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_save_launch_config_modal(&props, &cb)
            });

        let workspace_trust_modal = self
            .overlays
            .workspace_trust_modal
            .as_ref()
            .filter(|_| workspace_trust_phase.is_mounted())
            .map(|modal_state| {
                let cb = Self::make_workspace_trust_callback(cx);
                let props = WorkspaceTrustRenderProps {
                    state: modal_state,
                    focused_a11y_node: close_confirm_focused_node,
                    presence: (workspace_trust_phase, workspace_trust_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_workspace_trust_modal(&props, &cb)
            });

        let manage_launch_configs_modal = (manage_launch_phase.is_mounted()
            && self.overlays.manage_launch_configs_open)
            .then(|| {
                let configs = self.launch_config_summaries();
                let trusted = self.trusted_workspace_entries();
                let cb = Self::make_manage_launch_configs_callback(cx);
                let props = ManageLaunchConfigsRenderProps {
                    configs: &configs,
                    trusted_workspaces: &trusted,
                    focused_a11y_node: close_confirm_focused_node,
                    presence: (manage_launch_phase, manage_launch_progress),
                    i18n,
                    theme: &self.chrome.theme,
                    motion: self.chrome.motion,
                };
                render_manage_launch_configs_modal(&props, &cb)
            });

        // 8. Responsive Simultaneous Panel Clamping: guarantee the terminal viewport never
        //    crushes below `min_center_w` even when SSH sidebar + SFTP right drawer are both open.
        let vp_metrics = view.viewport_metrics();
        let vp_w = vp_metrics.viewport_width_px();
        let vp_h = vp_metrics.viewport_height_px();
        let min_center_w = if vp_metrics.is_at_least_design_width(560.0) {
            240.0
        } else {
            (vp_w * 0.45).max(160.0)
        };
        let panel_budget = (vp_w - min_center_w).max(0.0);
        let left_min_px = vp_metrics.scale.to_px_f32(160.0).min(panel_budget);
        let left_dual_max_px = vp_metrics.scale.to_px_f32(320.0).max(left_min_px);
        let left_solo_max_px = vp_metrics.scale.to_px_f32(360.0);
        let right_solo_max_px = vp_metrics.scale.to_px_f32(540.0);
        let (max_left_panel_w, max_right_panel_w) = match (!sidebars.is_empty(), has_right_drawer) {
            (true, true) => {
                let left_cap = (panel_budget * 0.38)
                    .clamp(left_min_px, left_dual_max_px)
                    .min(panel_budget);
                let right_cap = (panel_budget - left_cap).max(0.0);
                (left_cap, right_cap)
            }
            (true, false) => (panel_budget.min(left_solo_max_px), 0.0),
            (false, true) => (0.0, panel_budget.min(right_solo_max_px)),
            (false, false) => (0.0, 0.0),
        };

        // 9. Center column: bounded top bars + workspace viewport (+ top-right toast) + bounded bottom bars
        let mut center_col = div()
            .flex_1()
            .min_w(px(min_center_w))
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .relative();

        for bar in top_terminal_bars {
            center_col =
                center_col.child(div().w_full().flex_shrink_0().overflow_hidden().child(bar));
        }

        let mut viewport_box = div()
            .flex_1()
            .min_h(px(120.0))
            .min_w(px(0.0))
            .w_full()
            .overflow_hidden()
            .relative()
            .child(workspace_area);

        // Subtle non-blocking seamless reconnect / session notice toast (Feature 13).
        // Anchored top-right inside the workspace viewport (clear of Telemetry top bar,
        // Broadcast bottom bar, bottom-right Env/SCP badges, and right scrollbar).
        let center_budget_w = (vp_w - max_left_panel_w - max_right_panel_w).max(min_center_w);
        let center_metrics = pawsh_ui::ViewportScaleMetrics::new(
            size(px(center_budget_w), view.viewport_size.height),
            vp_metrics.scale,
        );
        let toast_max_w = center_metrics.clamp_width_px(360.0, 180.0, 360.0, 30.0);
        let toast_full_w = true;
        if let Some(notice_item) = self.chrome.notice_slot.rendered().cloned() {
            let notice_phase = self.chrome.notice_slot.phase();
            let notice_exiting = self.chrome.notice_slot.is_exiting();
            let (tone, icon) = match notice_item.level {
                NoticeLevel::Info => (Tone::Accent, IconName::Info),
                NoticeLevel::Success => (Tone::Success, IconName::Check),
                NoticeLevel::Warning => (Tone::Warning, IconName::AlertTriangle),
                NoticeLevel::Error => (Tone::Danger, IconName::AlertCircle),
            };
            let weak_dismiss = cx.weak_entity();
            let mut toast = Toast::new(
                ElementId::from(("pawsh-session-notice-toast", notice_item.seq)),
                notice_item.message,
                &self.chrome.theme.components,
            )
            .tone(tone)
            .full_width(toast_full_w)
            .icon(icon)
            .close_icon(IconName::Close)
            .dismiss_tooltip(i18n.msg_shared(WorkbenchKey::TooltipDismiss))
            .presence(notice_phase, notice_progress)
            .motion(self.chrome.motion);
            if !notice_exiting {
                toast = toast.on_dismiss(move |_window, cx| {
                    let _ = weak_dismiss.update(cx, |wb, cx| {
                        wb.dismiss_active_notice(cx);
                    });
                });
            }
            let mut toast_anchor = div()
                .absolute()
                .top(ui_rem(12.0))
                .right(ui_rem(18.0))
                .max_w(toast_max_w)
                .when(toast_full_w, |d| d.w(toast_max_w))
                .child(toast);
            if !notice_exiting {
                toast_anchor =
                    toast_anchor.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }
            viewport_box = viewport_box.child(toast_anchor);
        } else if let Some(release) = update_snap.should_show_toast(&self.state.config.update) {
            let open_sink = sink.clone();
            let weak_dismiss = cx.weak_entity();
            let dismiss_ver = release.version.clone();
            let toast_msg =
                i18n.fmt_shared(AppSettingsKey::updates_toast_message(&release.version));
            let update_btn_label = i18n.msg_shared(AppSettingsKey::UpdatesToastAction);
            let update_toast = Toast::new(
                "pawsh-update-toast",
                toast_msg,
                &self.chrome.theme.components,
            )
            .tone(Tone::Accent)
            .full_width(toast_full_w)
            .icon(IconName::Download)
            .action(update_btn_label, move |window, cx| {
                open_sink(
                    HostAction::OpenSettingsTab(TAB_ABOUT.to_string()),
                    window,
                    cx,
                );
            })
            .close_icon(IconName::Close)
            .dismiss_tooltip(i18n.msg_shared(WorkbenchKey::TooltipDismiss))
            .motion(self.chrome.motion)
            .on_dismiss(move |_window, cx| {
                let _ = weak_dismiss.update(cx, |wb, cx| {
                    wb.services.updater.dismiss_banner_for(&dismiss_ver);
                    cx.notify();
                });
            });
            viewport_box = viewport_box.child(
                div()
                    .absolute()
                    .top(ui_rem(12.0))
                    .right(ui_rem(18.0))
                    .max_w(toast_max_w)
                    .when(toast_full_w, |d| d.w(toast_max_w))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(update_toast),
            );
        }

        center_col = center_col.child(viewport_box);

        if !bottom_terminal_bars.is_empty() {
            let max_bottom_h = vp_metrics
                .clamp_height_px(180.0, 96.0, 180.0, 0.0, 0.0)
                .min(px((vp_h * 0.38).max(96.0)));
            let mut bottom_wrap = div()
                .w_full()
                .flex_shrink_0()
                .max_h(max_bottom_h)
                .overflow_hidden()
                .flex()
                .flex_col();
            for bar in bottom_terminal_bars {
                bottom_wrap = bottom_wrap.child(bar);
            }
            center_col = center_col.child(bottom_wrap);
        }

        // Assemble main workspace row: clamped left sidebars + center column + clamped right drawers
        let mut workspace_row = div()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .overflow_hidden()
            .relative();

        for sb in sidebars {
            workspace_row =
                workspace_row.child(frame_docked_side_panel(sb, max_left_panel_w, &view, &sink));
        }

        workspace_row = workspace_row.child(center_col);

        for rd in right_drawers {
            workspace_row =
                workspace_row.child(frame_docked_side_panel(rd, max_right_panel_w, &view, &sink));
        }
        if let Some(ext_el) = external_drawer_el {
            workspace_row = workspace_row.child(ext_el);
        }

        // Root window container with Core + dynamic plugin GPUI action bindings
        let opaque_mode = self.chrome.theme.surface_style.backdrop_mode == BackdropMode::Opaque;
        let drag_release_wb = cx.weak_entity();
        let drag_release_bridge = canvas(
            |_, _, _| {},
            move |_bounds, (), window, _cx| {
                let wb_bubble = drag_release_wb.clone();
                let wb_capture = drag_release_wb;
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| match phase {
                    DispatchPhase::Capture => {
                        let wb_cleanup = wb_capture.clone();
                        window.defer(cx, move |_window, cx| {
                            let _ = wb_cleanup.update(cx, |wb, cx| {
                                if wb.layout.active_tab_drag.is_some() && !cx.has_active_drag() {
                                    wb.cancel_active_tab_drag(cx);
                                }
                            });
                        });
                    }
                    DispatchPhase::Bubble => {
                        if ev.button == MouseButton::Left && cx.has_active_drag() {
                            let pos = ev.position;
                            let wb_fin = wb_bubble.clone();
                            let _ = wb_fin.update(cx, |wb, cx| {
                                if wb.layout.active_tab_drag.is_some() {
                                    wb.complete_tab_drag_on_mouse_up(pos, window, cx);
                                }
                            });
                        }
                    }
                });
            },
        )
        .absolute()
        .w(px(0.0))
        .h(px(0.0));

        let mut root = div()
            .id("pawsh-root")
            .key_context("PawshWorkbench")
            .track_focus(&self.layout.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .when(opaque_mode, |d| d.bg(self.chrome.theme.window_bg))
            .text_color(self.chrome.theme.text)
            .when_some(
                pawsh_ui::resolve_ui_font(window.text_system()),
                Styled::font,
            )
            .on_drag_move::<TabDragPayload>(cx.listener(Self::on_root_tab_drag_move))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_key_up(cx.listener(Self::on_key_up))
            .on_action(cx.listener(Self::act_quit))
            .on_action(cx.listener(Self::act_new_local_tab))
            .on_action(cx.listener(Self::act_open_folder_tab))
            .on_action(cx.listener(Self::act_toggle_local_profiles))
            .on_action(
                cx.listener(|this, _: &OpenProfile1, w, cx| this.act_open_profile_index(0, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile2, w, cx| this.act_open_profile_index(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile3, w, cx| this.act_open_profile_index(2, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile4, w, cx| this.act_open_profile_index(3, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile5, w, cx| this.act_open_profile_index(4, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile6, w, cx| this.act_open_profile_index(5, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile7, w, cx| this.act_open_profile_index(6, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile8, w, cx| this.act_open_profile_index(7, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenProfile9, w, cx| this.act_open_profile_index(8, w, cx)),
            )
            .on_action(cx.listener(Self::act_new_window))
            .on_action(cx.listener(Self::act_close_tab))
            .on_action(cx.listener(Self::act_reopen_closed_tab))
            .on_action(cx.listener(Self::act_toggle_always_on_top))
            .on_action(cx.listener(Self::act_toggle_quake_window))
            .on_action(cx.listener(Self::act_next_tab))
            .on_action(cx.listener(Self::act_prev_tab))
            .on_action(
                cx.listener(|this, _: &SelectTab1, w, cx| this.act_select_tab_index(0, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab2, w, cx| this.act_select_tab_index(1, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab3, w, cx| this.act_select_tab_index(2, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab4, w, cx| this.act_select_tab_index(3, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab5, w, cx| this.act_select_tab_index(4, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab6, w, cx| this.act_select_tab_index(5, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab7, w, cx| this.act_select_tab_index(6, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab8, w, cx| this.act_select_tab_index(7, w, cx)),
            )
            .on_action(
                cx.listener(|this, _: &SelectTab9, w, cx| this.act_select_tab_index(8, w, cx)),
            )
            .on_action(cx.listener(Self::act_toggle_settings))
            .on_action(cx.listener(Self::act_font_zoom_in))
            .on_action(cx.listener(Self::act_font_zoom_out))
            .on_action(cx.listener(Self::act_font_zoom_reset))
            .on_action(cx.listener(Self::act_copy))
            .on_action(cx.listener(Self::act_paste))
            .on_action(cx.listener(Self::act_select_all))
            .on_action(cx.listener(Self::act_clear_scrollback))
            .on_action(cx.listener(Self::act_scroll_page_up))
            .on_action(cx.listener(Self::act_scroll_page_down))
            .on_action(cx.listener(Self::act_scroll_to_bottom))
            .on_action(cx.listener(Self::act_prev_prompt))
            .on_action(cx.listener(Self::act_next_prompt))
            .on_action(cx.listener(Self::act_select_last_output))
            .on_action(cx.listener(Self::act_copy_last_output))
            .on_action(cx.listener(Self::act_copy_last_command))
            .on_action(cx.listener(Self::act_rerun_last_command))
            .on_action(cx.listener(Self::act_dispatch_plugin_command))
            .child(ime_frame_start_probe())
            .child(drag_release_bridge);

        if chrome_layout.swap_bars {
            if let Some(bar) = bottom_bar {
                root = root.child(bar);
            }
            if let Some(banner) = config_recovery_banner {
                root = root.child(banner);
            } else if let Some(banner) = unknown_keys_banner {
                root = root.child(banner);
            }
            if let Some(banner) = update_rollback_banner {
                root = root.child(banner);
            }
            root = root.child(workspace_row);
            if let Some(tb) = titlebar {
                root = root.child(tb);
            }
        } else {
            if let Some(tb) = titlebar {
                root = root.child(tb);
            }
            if let Some(banner) = config_recovery_banner {
                root = root.child(banner);
            } else if let Some(banner) = unknown_keys_banner {
                root = root.child(banner);
            }
            if let Some(banner) = update_rollback_banner {
                root = root.child(banner);
            }
            root = root.child(workspace_row);
            if let Some(bar) = bottom_bar {
                root = root.child(bar);
            }
        }

        let has_modifier_observers = self.services.ui_extensions.has_modifier_observers();
        if has_modifier_observers || !self.sessions.desktop_pane_views.is_empty() {
            root = root.on_modifiers_changed(cx.listener(
                move |this, ev: &ModifiersChangedEvent, window, cx| {
                    if this.overlays.close_confirm_open {
                        return;
                    }
                    if !this.state.settings_open
                        && this.state.active_overlay.is_none()
                        && this.state.active_popover.is_none()
                        && this.overlays.history_overlay.is_none()
                        && !this.overlays.clear_history_confirm_open
                        && let Some((pane_id, _)) = this.state.active_pane_and_session()
                        && let Some(desktop) =
                            this.sessions.desktop_pane_views.get(&pane_id).cloned()
                    {
                        desktop.update(cx, |p, _| p.send_modifiers_changed(ev));
                    }
                    if has_modifier_observers {
                        let sink = Self::make_action_sink(cx);
                        let actions =
                            this.with_render_view(window, cx, |ui_ext, view, window, cx| {
                                ui_ext.dispatch_modifiers_changed(
                                    ev.modifiers,
                                    view,
                                    window,
                                    &sink,
                                    cx,
                                )
                            });
                        if !actions.is_empty() {
                            this.dispatch_host_actions(actions, window, cx);
                        }
                    }
                },
            ));
        }
        if has_modifier_observers {
            root = root.capture_any_mouse_down(cx.listener(
                |this, _ev: &MouseDownEvent, window, cx| {
                    let actions = this
                        .services
                        .ui_extensions
                        .dispatch_modifier_gesture_cancel(
                            ModifierCancelReason::MouseDown,
                            window,
                            cx,
                        );
                    if !actions.is_empty() {
                        this.dispatch_host_actions(actions, window, cx);
                    }
                },
            ));
        }

        // Non-layout Visual Environment Isolation perimeter border strips (Feature 15):
        // painted absolutely so switching environments causes zero layout shift / SIGWINCH
        // and preserves edge-flush OS window controls.
        if let Some(env_style) = &active_env_style
            && let Some(border_rgb) = env_style.border_color
            && env_style.border_width_px > 0.1
        {
            let bw = px(env_style.border_width_px);
            let border_color = rgb_to_hsla(border_rgb, 0.78);
            root = root
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(bw)
                        .bg(border_color),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right_0()
                        .w(bw)
                        .bg(border_color),
                );
        }

        if let Some((pane_rect, side, card, op, dragged_title)) = (!has_interactive_overlay)
            .then_some(local_split_anim)
            .flatten()
        {
            root = root.child(window_drag::render_split_drop_overlay(
                pane_rect,
                side,
                Some(card),
                op,
                dragged_title.as_deref(),
                &view,
            ));
        }

        if let Some(modal) = settings_modal {
            root = append_modal_layer_with_ime_scope(root, modal, !self.state.settings_open);
        }

        if let Some(modal) = settings_import_preview_modal {
            root = append_modal_layer_with_ime_scope(root, modal, false);
        }

        if let Some(modal) = settings_reset_confirm_modal {
            root = append_modal_layer_with_ime_scope(root, modal, false);
        }

        if let Some(modal) = profile_editor_modal {
            root = append_modal_layer_with_ime_scope(root, modal, false);
        }

        if let Some(pop) = popover_el {
            let mut pop_layer = div()
                .id("pawsh-popover-layer")
                .absolute()
                .inset_0()
                .child(pop);
            if !popover_exiting {
                let dismiss_left_sink = sink.clone();
                let dismiss_right_sink = sink.clone();
                pop_layer = pop_layer
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        dismiss_left_sink(HostAction::ClosePopover, window, cx);
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        cx.stop_propagation();
                        dismiss_right_sink(HostAction::ClosePopover, window, cx);
                    })
                    .on_scroll(|_, _, cx| cx.stop_propagation());
            }
            root = append_modal_layer_with_ime_scope(
                root,
                pop_layer.into_any_element(),
                popover_exiting,
            );
        }

        if let Some(modal) = overlay_el {
            let mut overlay_layer = div()
                .id("pawsh-overlay-layer")
                .absolute()
                .inset_0()
                .child(modal);
            if !overlay_exiting {
                overlay_layer = overlay_layer.occlude().cursor_default();
            }
            root = append_modal_layer_with_ime_scope(
                root,
                overlay_layer.into_any_element(),
                overlay_exiting,
            );
        }

        if let Some(modal) = close_confirm_modal {
            root =
                append_modal_layer_with_ime_scope(root, modal, !self.overlays.close_confirm_open);
        }

        if let Some(modal) = command_guard_modal {
            root = append_modal_layer_with_ime_scope(root, modal, command_guard_phase.is_exiting());
        }

        if let Some(modal) = mcp_approval_modal {
            root = append_modal_layer_with_ime_scope(root, modal, mcp_approval_phase.is_exiting());
        }

        if let Some(modal) = plugin_permission_modal {
            root = append_modal_layer_with_ime_scope(
                root,
                modal,
                plugin_permission_phase.is_exiting(),
            );
        }

        if let Some(modal) = transfer_progress_modal {
            root =
                append_modal_layer_with_ime_scope(root, modal, transfer_modal_phase.is_exiting());
        }

        if let Some(modal) = history_search_modal {
            root =
                append_modal_layer_with_ime_scope(root, modal, history_overlay_phase.is_exiting());
        }

        if let Some(modal) = clear_history_modal {
            root = append_modal_layer_with_ime_scope(
                root,
                modal,
                !self.overlays.clear_history_confirm_open,
            );
        }

        if let Some(modal) = manage_launch_configs_modal {
            root = append_modal_layer_with_ime_scope(root, modal, manage_launch_phase.is_exiting());
        }

        if let Some(modal) = save_launch_config_modal {
            root = append_modal_layer_with_ime_scope(root, modal, save_launch_phase.is_exiting());
        }

        if let Some(modal) = workspace_trust_modal {
            root =
                append_modal_layer_with_ime_scope(root, modal, workspace_trust_phase.is_exiting());
        }

        let plugin_blocks_terminal_ime = self
            .services
            .ui_extensions
            .any_plugin_blocks_terminal_ime(&view);
        let cross_window_drop_overlay = self
            .services
            .workspace_hub
            .cross_window_drag_preview_for(self.state.window_id)
            .map(|preview| window_drag::render_cross_window_drop_overlay(&preview, &view));
        self.layout.plugin_blocks_terminal_ime = plugin_blocks_terminal_ime;

        if !self.layout.ime_marked_text.is_empty() {
            let anchor = self.resolve_ime_anchor_bounds(window, cx);
            root = root.child(input::render_ime_preedit_overlay(
                &self.layout.ime_marked_text,
                anchor,
                window.viewport_size(),
                &self.chrome.theme,
            ));
        }

        let ime_entity = cx.entity();
        let ime_entity_prepaint = ime_entity.clone();
        let ime_focus = self.layout.focus_handle.clone();
        let ime_bridge = canvas(
            move |_, window, cx| {
                pawsh_components::finish_window_ime_caret_frame(window, cx);
                let should_sync_ime = {
                    let wb = ime_entity_prepaint.read(cx);
                    wb.state.config.terminal.auto_switch_ime_to_english
                        && wb.focused_terminal_pane_for_ime(window, cx)
                            != wb.layout.last_terminal_ime_focus
                };
                if should_sync_ime {
                    let weak = ime_entity_prepaint.downgrade();
                    window.defer(cx, move |window, cx| {
                        let _ = weak.update(cx, |wb, cx| {
                            wb.sync_terminal_auto_ime(window, cx);
                        });
                    });
                }
            },
            move |bounds, (), window, cx| {
                window.handle_input(&ime_focus, ElementInputHandler::new(bounds, ime_entity), cx);
            },
        )
        .absolute()
        .inset_0();
        root = root.child(ime_bridge);

        if let Some(drop_overlay) = cross_window_drop_overlay {
            root = root.child(drop_overlay);
        }

        let assembled = root.children(render_client_resize_handles(window));
        if let Some(reveal_dur) = self.chrome.initial_reveal_duration {
            let anim = self
                .chrome
                .motion
                .build_animation(reveal_dur, self.chrome.motion.panel_easing);
            assembled
                .with_animation("pawsh-workbench-initial-reveal", anim, |el, t| {
                    el.opacity(t.clamp(0.0, 1.0))
                })
                .into_any_element()
        } else {
            assembled.into_any_element()
        }
    }
}
