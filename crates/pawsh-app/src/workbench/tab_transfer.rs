//! Cross-window tab drag-and-drop, tab detachment to new windows, and live session adoption.

use super::state::{WorkspaceTab, layout_leaves};
use super::workspace_persistence::resolve_startup_window_size;
use super::{
    PawshWorkbench, WorkbenchStartupMode, all_workbench_windows, backdrop_blur,
    other_workbench_windows, window_drag, window_modes, workbench_from_window,
};
use crate::bootstrap::create_builtin_plugins;
use crate::cli::CliLaunchOptions;
use crate::workspace_hub::{
    AppSharedContext, DetachedSessionBundle, DetachedTabEntry, DetachedTabTransfer,
    PendingWindowAdoptRequest,
};
use gpui_kit::{
    AnyWindowHandle, AppContext, BorrowAppContext, Bounds, Context, DisplayId, DragMoveEvent,
    Pixels, Point, Window,
};
use pawsh_core::{LayoutNode, PaneId, SessionId, SpatialDirection, TabId, WindowId};
use pawsh_plugin_api::{
    AdoptedTabGroupInfo, AdoptedTabOrgMetadata, HostEvent, PaneSlotRect, PluginHost,
    TabDragPayload, TabDragVisualMode, TabOrganizationProvider, TerminalProgressState,
    TerminalProgressUpdate,
};
use pawsh_ui::UiExtensionRegistry;
use pawsh_ui::window_chrome::{gpui_background_appearance, pawsh_window_options_on_display};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl PawshWorkbench {
    /// Resolves the ordered transferable (non-plugin-view) `TabId`s represented by `payload`.
    pub(super) fn transferable_tabs_for_payload(&self, payload: &TabDragPayload) -> Vec<TabId> {
        match payload {
            TabDragPayload::Tab { tab_id, .. } => self
                .state
                .tabs
                .iter()
                .find(|t| t.id == *tab_id && !t.is_plugin_view())
                .map_or_else(Vec::new, |t| vec![t.id]),
            TabDragPayload::Group { group_id, .. } => {
                let Some(provider) = self
                    .services
                    .plugin_host
                    .services()
                    .get::<Arc<dyn TabOrganizationProvider>>()
                else {
                    return Vec::new();
                };
                let snap = provider.snapshot();
                let Some(group) = snap.groups.iter().find(|g| g.id == *group_id) else {
                    return Vec::new();
                };
                self.state
                    .tabs
                    .iter()
                    .filter(|t| !t.is_plugin_view() && group.tab_ids.contains(&t.id))
                    .map(|t| t.id)
                    .collect()
            }
            TabDragPayload::Pane {
                tab_id, pane_id, ..
            } => self
                .state
                .tabs
                .iter()
                .find(|t| {
                    t.id == *tab_id && !t.is_plugin_view() && t.layout.contains_pane(*pane_id)
                })
                .map_or_else(Vec::new, |t| vec![t.id]),
        }
    }

    /// Returns `true` if `payload` can be torn off into a brand-new window (leaves >= 1 tab open).
    pub(super) fn can_detach_payload_to_new_window(&self, payload: &TabDragPayload) -> bool {
        if let TabDragPayload::Pane {
            tab_id, pane_id, ..
        } = payload
        {
            return self
                .state
                .tabs
                .iter()
                .find(|t| {
                    t.id == *tab_id && !t.is_plugin_view() && t.layout.contains_pane(*pane_id)
                })
                .is_some_and(|t| t.layout.pane_count() > 1 || self.state.tabs.len() > 1);
        }
        let moving = self.transferable_tabs_for_payload(payload);
        !moving.is_empty() && moving.len() < self.state.tabs.len()
    }

    fn resolve_drag_preview_label_and_count(
        payload: &TabDragPayload,
        moving_ids: &[TabId],
    ) -> (String, usize, bool) {
        match payload {
            TabDragPayload::Tab { title, .. } => (title.clone(), moving_ids.len().max(1), false),
            TabDragPayload::Group { name, .. } => (name.clone(), moving_ids.len().max(1), true),
            TabDragPayload::Pane { title, .. } => (title.clone(), 1, false),
        }
    }

    /// Selects the underlying non-plugin-view tab to reveal when dragging the active tab into the
    /// workspace pane area: prefers `CoreState::last_active_tab`, then scans outward from the
    /// dragged tab's position (checking left neighbor first).
    pub(super) fn pick_split_fallback_tab(&self, dragged_tab_id: TabId) -> Option<&WorkspaceTab> {
        if let Some(prev_id) = self.state.last_active_tab
            && prev_id != dragged_tab_id
            && let Some(tab) = self
                .state
                .tabs
                .iter()
                .find(|t| t.id == prev_id && !t.is_plugin_view())
        {
            return Some(tab);
        }
        let dragged_idx = self
            .state
            .tabs
            .iter()
            .position(|t| t.id == dragged_tab_id)?;
        let len = self.state.tabs.len();
        for d in 1..len {
            if let Some(left_idx) = dragged_idx.checked_sub(d)
                && let Some(tab) = self.state.tabs.get(left_idx)
                && !tab.is_plugin_view()
            {
                return Some(tab);
            }
            if let Some(right_idx) = dragged_idx.checked_add(d)
                && let Some(tab) = self.state.tabs.get(right_idx)
                && !tab.is_plugin_view()
            {
                return Some(tab);
            }
        }
        None
    }

    /// Returns measured pane rects belonging to `target_tab`, or projects `target_tab`'s layout
    /// onto the union bounding box of the window's currently cached pane slots (Frame-0 before a
    /// newly revealed fallback tab paints).
    fn resolve_pane_slots_for_tab(&self, target_tab: &WorkspaceTab) -> Vec<PaneSlotRect> {
        let raw_panes = self
            .services
            .workspace_hub
            .window_pane_slots(self.state.window_id);
        let matching: Vec<PaneSlotRect> = raw_panes
            .iter()
            .copied()
            .filter(|r| {
                r.right > r.left + 1.0
                    && r.bottom > r.top + 1.0
                    && target_tab.layout.contains_pane(r.pane_id)
            })
            .collect();
        if !matching.is_empty() {
            return matching;
        }
        let Some(union) = window_drag::pane_slots_union_rect(&raw_panes) else {
            return Vec::new();
        };
        window_drag::project_layout_pane_slots(&target_tab.layout, union)
    }

    /// Returns `true` when `payload` has a valid non-self target tab/pane for in-window split drop.
    fn split_drop_target_exists(&self, payload: &TabDragPayload) -> bool {
        let Some(active_tab) = self.state.active_tab_ref() else {
            return false;
        };
        match payload {
            TabDragPayload::Tab { tab_id, .. } => {
                if !self
                    .state
                    .tabs
                    .iter()
                    .any(|t| t.id == *tab_id && !t.is_plugin_view())
                {
                    return false;
                }
                if *tab_id == active_tab.id {
                    self.pick_split_fallback_tab(*tab_id).is_some()
                } else {
                    !active_tab.is_plugin_view()
                }
            }
            TabDragPayload::Pane {
                tab_id, pane_id, ..
            } => {
                !active_tab.is_plugin_view()
                    && self.state.tabs.iter().any(|t| {
                        t.id == *tab_id && !t.is_plugin_view() && t.layout.contains_pane(*pane_id)
                    })
                    && !(*tab_id == active_tab.id && active_tab.layout.pane_count() <= 1)
            }
            TabDragPayload::Group { .. } => false,
        }
    }

    /// Restores a temporarily stashed `(active_tab, zoomed_pane)` without modifying
    /// `last_active_tab`. Returns `true` when active tab or zoom state changed.
    fn restore_stashed_active_tab(
        &mut self,
        stashed: (TabId, Option<PaneId>),
        sync_ui: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (orig_tab_id, orig_zoom) = stashed;
        let Some(orig_tab) = self.state.tabs.iter().find(|t| t.id == orig_tab_id) else {
            return false;
        };
        let valid_zoom = orig_zoom.filter(|pid| orig_tab.layout.contains_pane(*pid));
        let changed = self.state.active_tab != orig_tab_id || self.state.zoomed_pane != valid_zoom;
        self.state.active_tab = orig_tab_id;
        self.state.zoomed_pane = valid_zoom;
        if sync_ui && changed {
            self.sync_all_pane_focus_and_visibility(cx);
        }
        changed
    }

    /// Evaluates whether dragging `payload` at `pos` inside THIS window hovers a valid split-pane
    /// drop half (`Left`, `Right`, `Up`, or `Down`).
    pub(super) fn resolve_local_split_drop_preview(
        &self,
        payload: &TabDragPayload,
        origin_pos: Point<Pixels>,
        pos: Point<Pixels>,
        previous: Option<window_drag::SplitDropPreview>,
        window: &Window,
    ) -> Option<window_drag::SplitDropPreview> {
        if !self.services.ui_extensions.has_workspace_layout()
            || self.overlays.last_has_interactive_overlay
        {
            return None;
        }
        let active_tab = self.state.active_tab_ref()?;

        let (target_tab, excluded_pane, titlebar_guard) = match payload {
            TabDragPayload::Tab { tab_id, .. } => {
                if !self
                    .state
                    .tabs
                    .iter()
                    .any(|t| t.id == *tab_id && !t.is_plugin_view())
                {
                    return None;
                }
                let target_tab = if *tab_id == active_tab.id {
                    self.pick_split_fallback_tab(*tab_id)?
                } else {
                    if active_tab.is_plugin_view() {
                        return None;
                    }
                    active_tab
                };
                let src_chrome = self.current_chrome_layout();
                let src_tb_h = self
                    .chrome
                    .theme
                    .ui_scale()
                    .to_px_f32(src_chrome.titlebar_height());
                (
                    target_tab,
                    None,
                    Some(window_drag::TitlebarSplitGuard {
                        origin_pos,
                        viewport_size: window.viewport_size(),
                        titlebar_at_bottom: src_chrome.titlebar_at_bottom(),
                        titlebar_height: src_tb_h,
                    }),
                )
            }
            TabDragPayload::Pane {
                tab_id, pane_id, ..
            } => {
                if active_tab.is_plugin_view() {
                    return None;
                }
                let src_tab = self
                    .state
                    .tabs
                    .iter()
                    .find(|t| t.id == *tab_id && !t.is_plugin_view())?;
                if !src_tab.layout.contains_pane(*pane_id) {
                    return None;
                }
                if *tab_id == active_tab.id && active_tab.layout.pane_count() <= 1 {
                    return None;
                }
                (active_tab, Some(*pane_id), None)
            }
            TabDragPayload::Group { .. } => return None,
        };

        let panes = self.resolve_pane_slots_for_tab(target_tab);
        window_drag::hit_test_pane_split_zone(pos, &panes, excluded_pane, previous, titlebar_guard)
    }

    /// Evaluates whether dragging `payload` over another Pawsh window's session viewport hovers a
    /// valid split-pane drop half in that target window.
    pub(super) fn resolve_cross_window_split_target(
        &self,
        payload: &TabDragPayload,
        target_hit: &window_drag::CrossWindowHit,
        over_titlebar: bool,
        cx: &Context<Self>,
    ) -> Option<window_drag::SplitDropPreview> {
        if over_titlebar
            || matches!(payload, TabDragPayload::Group { .. })
            || self.transferable_tabs_for_payload(payload).is_empty()
        {
            return None;
        }
        let wb_entity = workbench_from_window(target_hit.target_handle, cx)?;
        let wb_ref = wb_entity.read(cx);
        if !wb_ref.services.ui_extensions.has_workspace_layout()
            || wb_ref.overlays.last_has_interactive_overlay
            || wb_ref
                .state
                .active_tab_ref()
                .is_none_or(WorkspaceTab::is_plugin_view)
        {
            return None;
        }
        let prev = self
            .services
            .workspace_hub
            .cross_window_drag_preview_for(target_hit.target_window_id)
            .and_then(|p| p.split_target)
            .map(|(pane_rect, side)| window_drag::SplitDropPreview {
                target_pane_id: pane_rect.pane_id,
                side,
                pane_rect,
            });
        let panes = self
            .services
            .workspace_hub
            .window_pane_slots(target_hit.target_window_id);
        window_drag::hit_test_pane_split_zone(target_hit.target_local_pos, &panes, None, prev, None)
    }

    fn defer_notify_window_by_id(target_window_id: WindowId, cx: &mut Context<Self>) {
        cx.defer(move |cx| {
            for (handle, wb_entity) in all_workbench_windows(cx) {
                if wb_entity.read(cx).state.window_id == target_window_id {
                    let _ = handle.update(cx, |_, _, cx| {
                        wb_entity.update(cx, |_, cx| cx.notify());
                    });
                    break;
                }
            }
        });
    }

    fn clear_local_tab_drag_indicator(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.layout.core_tab_drag_indicator.take().is_some() {
            cx.notify();
        }
        if let Some(provider) = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            && provider.drag_indicator().is_some()
        {
            let actions = provider.set_drag_indicator(None);
            if !actions.is_empty() {
                self.dispatch_host_actions(actions, window, cx);
            }
        }
    }

    pub(super) fn cancel_active_tab_drag(&mut self, cx: &mut Context<Self>) {
        let stashed = self
            .layout
            .active_tab_drag
            .take()
            .and_then(|s| s.stashed_active_tab);
        if let Some(stashed) = stashed {
            self.restore_stashed_active_tab(stashed, true, cx);
        }
        self.layout.core_tab_drag_indicator = None;
        self.layout.split_drop_preview = None;
        self.layout.split_drop_motion.reset();
        self.services
            .workspace_hub
            .set_tab_drag_visual_mode(TabDragVisualMode::InWindow);
        let (changed, prev_target, _) = self
            .services
            .workspace_hub
            .set_cross_window_drag_preview(None);
        if changed && let Some(prev) = prev_target {
            Self::defer_notify_window_by_id(prev, cx);
        }
        cx.notify();
    }

    /// Root-level `DispatchPhase::Capture` tracker for active tab/group drags.
    ///
    /// Runs continuously even when the pointer leaves the originating window (thanks to OS
    /// mouse capture), enabling real-time cross-window drop-target previews and live drag badges.
    pub(super) fn on_root_tab_drag_move(
        &mut self,
        ev: &DragMoveEvent<TabDragPayload>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let payload = ev.drag(cx).clone();
        if payload.source_window_id() != self.state.window_id {
            return;
        }
        let moving_ids = self.transferable_tabs_for_payload(&payload);
        if moving_ids.is_empty() {
            return;
        }
        let pos = ev.event.position;
        let origin_pos = self
            .layout
            .active_tab_drag
            .as_ref()
            .filter(|s| s.payload == payload)
            .map_or(pos, |s| s.origin_pos);
        let mut stashed_active_tab = self
            .layout
            .active_tab_drag
            .as_ref()
            .filter(|s| s.payload == payload)
            .and_then(|s| s.stashed_active_tab);
        let mut reveal_state_changed = false;

        let hit =
            window_drag::hit_test_other_workbench_window(self.state.window_id, pos, window, cx);

        let (resolved_slot, visual_mode, next_preview, next_local_split) =
            if let Some(ref target_hit) = hit {
                let slots = self
                    .services
                    .workspace_hub
                    .window_tab_slots(target_hit.target_window_id);
                let (target_bottom, target_tb_h) =
                    workbench_from_window(target_hit.target_handle, cx).map_or_else(
                        || {
                            let fallback_scale = pawsh_ui::UiScale::from_window(window);
                            (false, fallback_scale.to_px_f32(pawsh_ui::TITLEBAR_HEIGHT))
                        },
                        |wb| {
                            let wb_ref = wb.read(cx);
                            let cl = wb_ref.current_chrome_layout();
                            (
                                cl.titlebar_at_bottom(),
                                wb_ref
                                    .chrome
                                    .theme
                                    .ui_scale()
                                    .to_px_f32(cl.titlebar_height()),
                            )
                        },
                    );
                let slot = window_drag::resolve_tab_drop_slot_for_bar(
                    target_hit.target_local_pos,
                    target_hit.target_viewport_size,
                    &slots,
                    target_bottom,
                    target_tb_h,
                );
                let split_target = self
                    .resolve_cross_window_split_target(&payload, target_hit, slot.over_titlebar, cx)
                    .map(|s| (s.pane_rect, s.side));
                let (label, tab_count, is_group) =
                    Self::resolve_drag_preview_label_and_count(&payload, &moving_ids);
                let preview = crate::workspace_hub::CrossWindowDragPreview {
                    source_window_id: self.state.window_id,
                    target_window_id: target_hit.target_window_id,
                    label,
                    tab_count,
                    is_group,
                    target_tab_id: slot.target_tab_id,
                    place_after: slot.place_after,
                    insertion_x: slot.insertion_x,
                    over_titlebar: slot.over_titlebar,
                    split_target,
                };
                (
                    Some(slot),
                    TabDragVisualMode::DockIntoWindow,
                    Some(preview),
                    None,
                )
            } else {
                let local_split = self.resolve_local_split_drop_preview(
                    &payload,
                    origin_pos,
                    pos,
                    self.layout.split_drop_preview,
                    window,
                );
                let src_chrome = self.current_chrome_layout();
                let src_tb_h = self
                    .chrome
                    .theme
                    .ui_scale()
                    .to_px_f32(src_chrome.titlebar_height());
                let tb_guard = window_drag::TitlebarSplitGuard {
                    origin_pos,
                    viewport_size: window.viewport_size(),
                    titlebar_at_bottom: src_chrome.titlebar_at_bottom(),
                    titlebar_height: src_tb_h,
                };
                let in_tb_guard = window_drag::is_in_titlebar_split_guard(pos, tb_guard);
                let outside_win =
                    window_drag::is_outside_window_bounds(pos, window.viewport_size());
                let in_pane_union = window_drag::pane_slots_union_rect(
                    &self
                        .services
                        .workspace_hub
                        .window_pane_slots(self.state.window_id),
                )
                .is_some_and(|u| window_drag::point_in_rect(pos, u));

                if let TabDragPayload::Tab { tab_id, .. } = &payload {
                    if stashed_active_tab.is_none()
                        && *tab_id == self.state.active_tab
                        && let Some(preview) = local_split
                    {
                        if let Some(fallback_tab_id) = self.tab_id_for_pane(preview.target_pane_id)
                            && fallback_tab_id != *tab_id
                        {
                            stashed_active_tab = Some((*tab_id, self.state.zoomed_pane));
                            self.state.active_tab = fallback_tab_id;
                            self.state.zoomed_pane = None;
                            self.sync_all_pane_focus_and_visibility(cx);
                            reveal_state_changed = true;
                        }
                    } else if let Some(stashed) = stashed_active_tab
                        && local_split.is_none()
                        && !outside_win
                        && (in_tb_guard || !in_pane_union)
                    {
                        if self.restore_stashed_active_tab(stashed, true, cx) {
                            reveal_state_changed = true;
                        }
                        stashed_active_tab = None;
                    }
                }

                let mode = if local_split.is_some()
                    || (!outside_win
                        && in_pane_union
                        && !in_tb_guard
                        && self.services.ui_extensions.has_workspace_layout()
                        && matches!(
                            payload,
                            TabDragPayload::Tab { .. } | TabDragPayload::Pane { .. }
                        )
                        && self.split_drop_target_exists(&payload))
                {
                    TabDragVisualMode::InWindow
                } else if self.can_detach_payload_to_new_window(&payload)
                    && window_drag::should_tear_off_tab_drag_for_bar(
                        origin_pos,
                        pos,
                        window.viewport_size(),
                        src_chrome.titlebar_at_bottom(),
                        src_tb_h,
                    )
                {
                    TabDragVisualMode::DetachNewWindow
                } else {
                    TabDragVisualMode::InWindow
                };
                (None, mode, None, local_split)
            };

        if self.layout.split_drop_preview != next_local_split || reveal_state_changed {
            self.layout.split_drop_preview = next_local_split;
            if next_local_split.is_none() {
                self.layout.split_drop_motion.reset();
            }
            cx.notify();
        }
        self.services
            .workspace_hub
            .set_tab_drag_visual_mode(visual_mode);
        let (preview_changed, prev_target, next_target) = self
            .services
            .workspace_hub
            .set_cross_window_drag_preview(next_preview);
        if hit.is_some() || next_local_split.is_some() {
            self.clear_local_tab_drag_indicator(window, cx);
        }
        if preview_changed {
            if let Some(prev) = prev_target {
                Self::defer_notify_window_by_id(prev, cx);
            }
            if let Some(next) = next_target
                && Some(next) != prev_target
            {
                Self::defer_notify_window_by_id(next, cx);
            }
        }

        self.layout.active_tab_drag = Some(window_drag::ActiveTabDragSession {
            payload,
            origin_pos,
            last_pos: pos,
            last_target: hit,
            last_slot: resolved_slot,
            stashed_active_tab,
        });
    }

    /// Completes an active tab/group drag on pointer release when no child `on_drop` consumed it.
    pub(super) fn complete_tab_drag_on_mouse_up(
        &mut self,
        release_pos: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.layout.active_tab_drag.take() else {
            return;
        };
        let stashed_active_tab = session.stashed_active_tab;
        let prev_split = self.layout.split_drop_preview.take();
        self.layout.split_drop_motion.reset();
        self.layout.core_tab_drag_indicator = None;
        self.services
            .workspace_hub
            .set_tab_drag_visual_mode(TabDragVisualMode::InWindow);
        let (preview_changed, prev_target, _) = self
            .services
            .workspace_hub
            .set_cross_window_drag_preview(None);
        if preview_changed && let Some(prev) = prev_target {
            Self::defer_notify_window_by_id(prev, cx);
        }
        let _ = cx.stop_active_drag(window);

        let hit = window_drag::hit_test_other_workbench_window(
            self.state.window_id,
            release_pos,
            window,
            cx,
        );

        if let Some(target_hit) = hit {
            let slots = self
                .services
                .workspace_hub
                .window_tab_slots(target_hit.target_window_id);
            let (target_bottom, target_tb_h) = workbench_from_window(target_hit.target_handle, cx)
                .map_or_else(
                    || {
                        let fallback_scale = pawsh_ui::UiScale::from_window(window);
                        (false, fallback_scale.to_px_f32(pawsh_ui::TITLEBAR_HEIGHT))
                    },
                    |wb| {
                        let wb_ref = wb.read(cx);
                        let cl = wb_ref.current_chrome_layout();
                        (
                            cl.titlebar_at_bottom(),
                            wb_ref
                                .chrome
                                .theme
                                .ui_scale()
                                .to_px_f32(cl.titlebar_height()),
                        )
                    },
                );
            let slot = window_drag::resolve_tab_drop_slot_for_bar(
                target_hit.target_local_pos,
                target_hit.target_viewport_size,
                &slots,
                target_bottom,
                target_tb_h,
            );
            let target_split = self
                .resolve_cross_window_split_target(
                    &session.payload,
                    &target_hit,
                    slot.over_titlebar,
                    cx,
                )
                .map(|s| (s.target_pane_id, s.side));
            if let Some(stashed) = stashed_active_tab {
                self.restore_stashed_active_tab(stashed, false, cx);
            }
            self.transfer_payload_to_window(
                &session.payload,
                target_hit.target_window_id,
                Some(target_hit.target_handle),
                slot.target_tab_id,
                slot.place_after,
                target_split,
                window,
                cx,
            );
            return;
        }

        if let Some(local_split) = self.resolve_local_split_drop_preview(
            &session.payload,
            session.origin_pos,
            release_pos,
            prev_split,
            window,
        ) {
            match &session.payload {
                TabDragPayload::Tab { tab_id, .. } => {
                    if let Some(stashed) = stashed_active_tab {
                        self.restore_stashed_active_tab(stashed, false, cx);
                    }
                    let docked = self.dock_tab_into_pane_split(
                        *tab_id,
                        local_split.target_pane_id,
                        local_split.side,
                        window,
                        cx,
                    );
                    if !docked && stashed_active_tab.is_some() {
                        self.sync_all_pane_focus_and_visibility(cx);
                        cx.notify();
                    }
                }
                TabDragPayload::Pane { pane_id, .. } => {
                    self.move_pane_into_split(
                        *pane_id,
                        local_split.target_pane_id,
                        local_split.side,
                        window,
                        cx,
                    );
                }
                TabDragPayload::Group { .. } => {}
            }
            return;
        }

        let src_chrome = self.current_chrome_layout();
        let src_tb_h = self
            .chrome
            .theme
            .ui_scale()
            .to_px_f32(src_chrome.titlebar_height());
        let tb_guard = window_drag::TitlebarSplitGuard {
            origin_pos: session.origin_pos,
            viewport_size: window.viewport_size(),
            titlebar_at_bottom: src_chrome.titlebar_at_bottom(),
            titlebar_height: src_tb_h,
        };
        let in_tb_guard = window_drag::is_in_titlebar_split_guard(release_pos, tb_guard);
        let outside_win =
            window_drag::is_outside_window_bounds(release_pos, window.viewport_size());
        let in_pane_union = window_drag::pane_slots_union_rect(
            &self
                .services
                .workspace_hub
                .window_pane_slots(self.state.window_id),
        )
        .is_some_and(|u| window_drag::point_in_rect(release_pos, u));
        let on_divider_inside_revealed = !outside_win
            && in_pane_union
            && !in_tb_guard
            && self.services.ui_extensions.has_workspace_layout()
            && stashed_active_tab.is_some();

        if !on_divider_inside_revealed
            && self.can_detach_payload_to_new_window(&session.payload)
            && window_drag::should_tear_off_tab_drag_for_bar(
                session.origin_pos,
                release_pos,
                window.viewport_size(),
                src_chrome.titlebar_at_bottom(),
                src_tb_h,
            )
        {
            if let Some(stashed) = stashed_active_tab {
                self.restore_stashed_active_tab(stashed, false, cx);
            }
            let default_win_size = resolve_startup_window_size(&self.state.config.window);
            let placement = window_drag::resolve_tear_off_window_placement_with_default_size(
                window,
                release_pos,
                default_win_size,
                cx,
            );
            self.detach_payload_to_new_window(&session.payload, Some(placement), window, cx);
            return;
        }

        if let Some(stashed) = stashed_active_tab {
            self.restore_stashed_active_tab(stashed, true, cx);
        }
        cx.notify();
    }

    /// Extracts one or more live terminal tabs (preserving split panes, live workers, pins,
    /// optional group info, watermarks, and OSC 9;4 progress) WITHOUT closing any PTY/SSH session.
    pub(super) fn extract_live_tabs_transfer(
        &mut self,
        tab_ids: &[TabId],
        dragged_group_id: Option<u64>,
        target_tab_id: Option<TabId>,
        place_after: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DetachedTabTransfer> {
        let moving_ids: Vec<TabId> = self
            .state
            .tabs
            .iter()
            .filter(|t| !t.is_plugin_view() && tab_ids.contains(&t.id))
            .map(|t| t.id)
            .collect();
        if moving_ids.is_empty() {
            return None;
        }

        let org_provider = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>();
        let tab_org_meta = org_provider.as_ref().map(|provider| {
            let snap = provider.snapshot();
            let pinned_tabs: Vec<TabId> = moving_ids
                .iter()
                .copied()
                .filter(|id| snap.pinned_tabs.contains(id))
                .collect();
            let (group, group_tabs) = if let Some(gid) = dragged_group_id
                && let Some(g) = snap.groups.iter().find(|g| g.id == gid)
            {
                (
                    Some(AdoptedTabGroupInfo {
                        name: g.name.clone(),
                        color: g.color.clone(),
                        collapsed: g.collapsed,
                    }),
                    moving_ids
                        .iter()
                        .copied()
                        .filter(|id| g.tab_ids.contains(id))
                        .collect(),
                )
            } else {
                (None, Vec::new())
            };
            let tab_watermarks: Vec<_> = moving_ids
                .iter()
                .copied()
                .filter_map(|id| provider.resolve_tab_watermark(id).map(|wm| (id, wm)))
                .collect();
            AdoptedTabOrgMetadata {
                pinned_tabs,
                group,
                group_tabs,
                tab_watermarks,
            }
        });

        let previous_active = self.state.active_tab;
        let first_removed_idx = self
            .state
            .tabs
            .iter()
            .position(|t| moving_ids.contains(&t.id))
            .unwrap_or(0);

        let mut extracted_tabs: Vec<DetachedTabEntry> = Vec::with_capacity(moving_ids.len());
        let mut sessions = HashMap::new();
        let mut closed_tab_ids = Vec::with_capacity(moving_ids.len());
        let mut remaining_tabs = Vec::with_capacity(self.state.tabs.len());

        for tab in self.state.tabs.drain(..) {
            if !moving_ids.contains(&tab.id) {
                remaining_tabs.push(tab);
                continue;
            }
            let tab_id = tab.id;
            closed_tab_ids.push(tab_id);
            let progress = self.state.tab_progress.remove(&tab_id);
            for (pid, sid) in tab.terminal_leaves() {
                self.sessions.observer_bridge.detach_session(sid);
                self.sessions.pane_views.remove(&pid);
                if let Some(desktop) = self.sessions.desktop_pane_views.remove(&pid) {
                    desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
                }
                self.sessions.workers_map.write().remove(&sid);
                self.overlays.search_overlay_store.remove(sid);
                self.sessions.command_line_tracker.remove_session(sid);
                if self.state.zoomed_pane == Some(pid) {
                    self.state.zoomed_pane = None;
                }
                if let (Some(meta), Some((worker, dirty_slot))) = (
                    self.state.sessions.remove(&sid),
                    self.sessions.manager.detach_session(sid),
                ) {
                    sessions.insert(
                        sid,
                        DetachedSessionBundle {
                            meta,
                            worker,
                            dirty_slot,
                        },
                    );
                }
            }
            extracted_tabs.push(DetachedTabEntry { tab, progress });
        }
        self.state.tabs = remaining_tabs;

        let active_tab_id = if extracted_tabs.iter().any(|e| e.tab.id == previous_active) {
            previous_active
        } else {
            extracted_tabs[0].tab.id
        };

        if !self.state.tabs.is_empty() && closed_tab_ids.contains(&self.state.active_tab) {
            let next_idx = first_removed_idx.min(self.state.tabs.len() - 1);
            self.state.active_tab = self.state.tabs[next_idx].id;
        }
        if self
            .state
            .last_active_tab
            .is_some_and(|id| id == self.state.active_tab || closed_tab_ids.contains(&id))
        {
            self.state.last_active_tab = None;
        }
        self.state.recompute_all_tab_progress();
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);

        let mut follow = VecDeque::new();
        for tab_id in closed_tab_ids {
            self.broadcast_host_event(&HostEvent::TabClosed { tab_id }, &mut follow, window, cx);
        }
        if !self.state.tabs.is_empty() {
            let active = self.state.active_tab;
            self.broadcast_host_event(
                &HostEvent::ActiveTabChanged(active),
                &mut follow,
                window,
                cx,
            );
        }
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        self.bump_shared_ui_revision(cx);
        cx.notify();

        Some(DetachedTabTransfer {
            source_window_id: self.state.window_id,
            tabs: extracted_tabs,
            active_tab_id,
            sessions,
            tab_org: tab_org_meta,
            target_tab_id,
            place_after,
            target_split: None,
        })
    }

    /// Extracts a single live split pane (or its sole-pane tab) into a [`DetachedTabTransfer`]
    /// without closing any PTY/SSH session or the remaining panes of the parent tab.
    pub(super) fn extract_live_pane_transfer(
        &mut self,
        pane_id: PaneId,
        target_tab_id: Option<TabId>,
        place_after: bool,
        target_split: Option<(PaneId, SpatialDirection)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<DetachedTabTransfer> {
        let tab_idx = self
            .state
            .tabs
            .iter()
            .position(|t| !t.is_plugin_view() && t.layout.contains_pane(pane_id))?;
        if self.state.tabs[tab_idx].layout.pane_count() <= 1 {
            let tab_id = self.state.tabs[tab_idx].id;
            let mut transfer = self.extract_live_tabs_transfer(
                &[tab_id],
                None,
                target_tab_id,
                place_after,
                window,
                cx,
            )?;
            transfer.target_split = target_split;
            return Some(transfer);
        }

        let source_tab_id = self.state.tabs[tab_idx].id;
        let carried_watermark = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .and_then(|provider| provider.resolve_tab_watermark(source_tab_id));

        let placeholder = LayoutNode::leaf(pane_id, SessionId::new());
        let old_layout = std::mem::replace(&mut self.state.tabs[tab_idx].layout, placeholder);
        let (extracted, remaining) = match old_layout.extract_pane(pane_id) {
            Ok((extracted, Some(remaining))) => (extracted, remaining),
            Ok((extracted, None)) => {
                self.state.tabs[tab_idx].layout =
                    LayoutNode::leaf(extracted.pane_id, extracted.session_id);
                return None;
            }
            Err(restored) => {
                self.state.tabs[tab_idx].layout = restored;
                return None;
            }
        };
        self.state.tabs[tab_idx].layout = remaining;
        if self.state.tabs[tab_idx].focused_pane == pane_id
            && let Some((next_focus, _)) = layout_leaves(&self.state.tabs[tab_idx].layout)
                .first()
                .copied()
        {
            self.state.tabs[tab_idx].focused_pane = next_focus;
        }

        let pid = extracted.pane_id;
        let sid = extracted.session_id;
        self.sessions.observer_bridge.detach_session(sid);
        self.sessions.pane_views.remove(&pid);
        if let Some(desktop) = self.sessions.desktop_pane_views.remove(&pid) {
            desktop.update(cx, |p, cx| p.release_gpu_resources(window, cx));
        }
        self.sessions.workers_map.write().remove(&sid);
        self.overlays.search_overlay_store.remove(sid);
        self.sessions.command_line_tracker.remove_session(sid);
        if self.state.zoomed_pane == Some(pid) {
            self.state.zoomed_pane = None;
        }

        let mut sessions = HashMap::new();
        let mut title = "Shell".to_string();
        let mut progress = None;
        if let (Some(meta), Some((worker, dirty_slot))) = (
            self.state.sessions.remove(&sid),
            self.sessions.manager.detach_session(sid),
        ) {
            title.clone_from(&meta.title);
            progress = meta.progress;
            sessions.insert(
                sid,
                DetachedSessionBundle {
                    meta,
                    worker,
                    dirty_slot,
                },
            );
        }

        let tab = WorkspaceTab::single_pane(title, pid, sid);
        let active_tab_id = tab.id;
        let tab_org = carried_watermark.map(|wm| AdoptedTabOrgMetadata {
            pinned_tabs: Vec::new(),
            group: None,
            group_tabs: Vec::new(),
            tab_watermarks: vec![(active_tab_id, wm)],
        });
        self.state.recompute_all_tab_progress();
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        self.bump_shared_ui_revision(cx);
        cx.notify();

        Some(DetachedTabTransfer {
            source_window_id: self.state.window_id,
            tabs: vec![DetachedTabEntry { tab, progress }],
            active_tab_id,
            sessions,
            tab_org,
            target_tab_id,
            place_after,
            target_split,
        })
    }

    /// Tears off a single tab, tab group, or split pane into a newly spawned `PawshWorkbench`
    /// window owning the live sessions, optionally anchored at `placement`.
    pub(super) fn detach_payload_to_new_window(
        &mut self,
        payload: &TabDragPayload,
        placement: Option<(Bounds<Pixels>, Option<DisplayId>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_detach_payload_to_new_window(payload) {
            return;
        }
        let transfer = match payload {
            TabDragPayload::Pane { pane_id, .. } => {
                self.extract_live_pane_transfer(*pane_id, None, true, None, window, cx)
            }
            TabDragPayload::Tab { .. } | TabDragPayload::Group { .. } => {
                let moving_ids = self.transferable_tabs_for_payload(payload);
                if moving_ids.is_empty() || moving_ids.len() >= self.state.tabs.len() {
                    return;
                }
                let dragged_group_id = match payload {
                    TabDragPayload::Group { group_id, .. } => Some(*group_id),
                    TabDragPayload::Tab { .. } | TabDragPayload::Pane { .. } => None,
                };
                self.extract_live_tabs_transfer(
                    &moving_ids,
                    dragged_group_id,
                    None,
                    true,
                    window,
                    cx,
                )
            }
        };
        let Some(transfer) = transfer else {
            return;
        };
        self.spawn_window_for_transfer(transfer, placement, window, cx);
    }

    /// Tears off `tab_id` into a newly spawned `PawshWorkbench` window owning the live sessions.
    pub(super) fn detach_tab_to_new_window(
        &mut self,
        tab_id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.tabs.len() <= 1 {
            return;
        }
        let Some(transfer) =
            self.extract_live_tabs_transfer(&[tab_id], None, None, true, window, cx)
        else {
            return;
        };
        self.spawn_window_for_transfer(transfer, None, window, cx);
    }

    fn spawn_window_for_transfer(
        &mut self,
        transfer: DetachedTabTransfer,
        placement: Option<(Bounds<Pixels>, Option<DisplayId>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let config_store = self.state.config_store.clone();
        let config = self.state.config.clone();
        let cli_opts = if cx.has_global::<AppSharedContext>() {
            cx.global::<AppSharedContext>()
                .cli_opts
                .for_secondary_window()
        } else {
            CliLaunchOptions::default()
        };

        let mut plugin_host = PluginHost::with_global_i18n();
        let mut ui_extensions = UiExtensionRegistry::new();
        let (domain_plugins, ui_plugins) = create_builtin_plugins(config_store.root_dir());
        for res in plugin_host.register_batch(domain_plugins) {
            if let Err(err) = res {
                tracing::warn!(%err, "failed to register domain plugin in torn-off window");
            }
        }
        #[cfg(feature = "external-plugins")]
        if let Some(ext_host) = cx
            .try_global::<AppSharedContext>()
            .and_then(|s| s.external_plugin_host.clone())
            && let Err(err) =
                crate::bootstrap::register_external_plugin_host(&mut plugin_host, &ext_host)
        {
            tracing::warn!(%err, "failed to register external plugin runtime in torn-off window");
        }
        ui_extensions.register_batch(ui_plugins);

        let default_win_size = resolve_startup_window_size(&self.state.config.window);
        let (bounds, display_id) = placement.unwrap_or_else(|| {
            window_drag::resolve_cascaded_window_placement_with_default_size(
                Some(window),
                default_win_size,
                cx,
            )
        });
        let bg_appearance =
            gpui_background_appearance(self.chrome.theme.surface_style.backdrop_mode);
        let options = pawsh_window_options_on_display(bounds, display_id, bg_appearance);
        let token = self.services.workspace_hub.stage_detached_tab(transfer);
        let hub_for_spawn = Arc::clone(&self.services.workspace_hub);

        let opening = gpui_kit::open_window(options, cx, move |new_window, cx| {
            let mode = hub_for_spawn.take_staged_tab(token).map_or(
                WorkbenchStartupMode::Default,
                WorkbenchStartupMode::AdoptedTab,
            );
            cx.new(|cx| {
                PawshWorkbench::new_with_startup(
                    config_store,
                    config,
                    plugin_host,
                    ui_extensions,
                    cli_opts,
                    mode,
                    new_window,
                    cx,
                )
            })
        });
        cx.spawn(async move |_this, cx| {
            if let Ok((handle, _)) = opening.await {
                let _ = handle.update(cx, |_, new_win, _| {
                    new_win.activate_window();
                });
            }
        })
        .detach();
        self.schedule_workspace_state_save(window, cx);
    }

    /// Moves a tab, tab group, or split pane live from THIS window directly into `target_window_id`.
    #[allow(
        clippy::too_many_arguments,
        reason = "cross-window tab transfer threads drag payload, target window/tab/split, placement, and GPUI context"
    )]
    pub(super) fn transfer_payload_to_window(
        &mut self,
        payload: &TabDragPayload,
        target_window_id: WindowId,
        target_handle: Option<AnyWindowHandle>,
        target_tab_id: Option<TabId>,
        place_after: bool,
        target_split: Option<(PaneId, SpatialDirection)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if target_window_id == self.state.window_id {
            return;
        }
        let transfer = match payload {
            TabDragPayload::Pane { pane_id, .. } => self.extract_live_pane_transfer(
                *pane_id,
                target_tab_id,
                place_after,
                target_split,
                window,
                cx,
            ),
            TabDragPayload::Tab { .. } | TabDragPayload::Group { .. } => {
                let moving_ids = self.transferable_tabs_for_payload(payload);
                if moving_ids.is_empty() {
                    return;
                }
                let dragged_group_id = match payload {
                    TabDragPayload::Group { group_id, .. } => Some(*group_id),
                    TabDragPayload::Tab { .. } | TabDragPayload::Pane { .. } => None,
                };
                self.extract_live_tabs_transfer(
                    &moving_ids,
                    dragged_group_id,
                    target_tab_id,
                    place_after,
                    window,
                    cx,
                )
                .map(|mut t| {
                    t.target_split = target_split;
                    t
                })
            }
        };
        let Some(transfer) = transfer else {
            return;
        };

        self.services
            .workspace_hub
            .queue_incoming_tab(target_window_id, transfer);

        let self_window = window.window_handle();
        let resolved_handle = target_handle.or_else(|| {
            other_workbench_windows(self_window, cx)
                .into_iter()
                .find_map(|(h, wb)| (wb.read(cx).state.window_id == target_window_id).then_some(h))
        });
        if let Some(handle) = resolved_handle {
            cx.defer(move |cx| {
                if let Some(wb_entity) = workbench_from_window(handle, cx) {
                    let _ = handle.update(cx, |_, target_win, cx| {
                        wb_entity.update(cx, |wb, cx| {
                            wb.process_pending_cross_window_tab_transfers(target_win, cx);
                        });
                    });
                }
            });
        }
        if cx.has_global::<AppSharedContext>() {
            let mut next_transfer_rev = self.services.last_seen_tab_transfer_rev;
            let mut next_shared_rev = self.services.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_tab_transfer_revision();
                next_transfer_rev = shared.tab_transfer_revision;
                next_shared_rev = shared.revision;
            });
            self.services.last_seen_tab_transfer_rev = next_transfer_rev;
            self.services.last_seen_shared_rev = next_shared_rev;
        }

        // If we handed away our last live tab to another existing window, close this shell cleanly.
        if self.state.tabs.is_empty() {
            self.chrome.force_closing = true;
            tracing::info!(
                window_id = %self.state.window_id,
                open_tabs = self.state.tabs.len(),
                "closing Pawsh window after transferring last tab"
            );
            self.chrome.window_alive.store(false, Ordering::Release);
            self.chrome.last_applied_taskbar_progress = Some(TerminalProgressUpdate::hidden());
            window_modes::apply_taskbar_progress(window, TerminalProgressUpdate::hidden());
            self.chrome.system_tray.remove_tray_icon();
            self.services
                .workspace_hub
                .unregister_window(self.state.window_id);
            self.services
                .workspace_hub
                .remove_window_snapshot(self.state.window_id);
            self.flush_workspace_state_sync_excluding(self.state.window_id, window);
            backdrop_blur::remove_window_backdrop_blur(window, cx);
            window.remove_window();
            return;
        }
        self.schedule_workspace_state_save(window, cx);
    }

    /// Requests `source_window_id` to detach `tab_id` and transfer it live into THIS window.
    pub(super) fn request_cross_window_tab_adopt(
        &mut self,
        source_window_id: WindowId,
        tab_id: TabId,
        target_tab_id: Option<TabId>,
        place_after: bool,
        cx: &mut Context<Self>,
    ) {
        if source_window_id == self.state.window_id {
            return;
        }
        self.services
            .workspace_hub
            .queue_adopt_request(PendingWindowAdoptRequest {
                source_window_id,
                tab_id,
                target_window_id: self.state.window_id,
                target_tab_id,
                place_after,
            });
        if cx.has_global::<AppSharedContext>() {
            let mut next_transfer_rev = self.services.last_seen_tab_transfer_rev;
            let mut next_shared_rev = self.services.last_seen_shared_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_tab_transfer_revision();
                next_transfer_rev = shared.tab_transfer_revision;
                next_shared_rev = shared.revision;
            });
            self.services.last_seen_tab_transfer_rev = next_transfer_rev;
            self.services.last_seen_shared_rev = next_shared_rev;
        }
    }

    /// Processes outgoing cross-window adopt requests and incoming live tab merges.
    pub(super) fn process_pending_cross_window_tab_transfers(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 1. Outgoing requests where another window asked us to hand over one of our tabs.
        let outgoing = self
            .services
            .workspace_hub
            .take_adopt_requests(self.state.window_id);
        let mut sent_any = false;
        for req in outgoing {
            if let Some(transfer) = self.extract_live_tabs_transfer(
                &[req.tab_id],
                None,
                req.target_tab_id,
                req.place_after,
                window,
                cx,
            ) {
                self.services
                    .workspace_hub
                    .queue_incoming_tab(req.target_window_id, transfer);
                sent_any = true;
            }
        }
        if sent_any {
            if cx.has_global::<AppSharedContext>() {
                let mut next_transfer_rev = self.services.last_seen_tab_transfer_rev;
                let mut next_shared_rev = self.services.last_seen_shared_rev;
                cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                    shared.bump_tab_transfer_revision();
                    next_transfer_rev = shared.tab_transfer_revision;
                    next_shared_rev = shared.revision;
                });
                self.services.last_seen_tab_transfer_rev = next_transfer_rev;
                self.services.last_seen_shared_rev = next_shared_rev;
            }
            // If we handed away our last live tab to another window, close this empty shell window cleanly!
            if self.state.tabs.is_empty() {
                self.chrome.force_closing = true;
                self.chrome.window_alive.store(false, Ordering::Release);
                self.chrome.system_tray.remove_tray_icon();
                self.services
                    .workspace_hub
                    .unregister_window(self.state.window_id);
                self.services
                    .workspace_hub
                    .remove_window_snapshot(self.state.window_id);
                self.flush_workspace_state_sync_excluding(self.state.window_id, window);
                backdrop_blur::remove_window_backdrop_blur(window, cx);
                window.remove_window();
                return;
            }
        }

        // 2. Incoming detached live tabs routed to this window.
        let incoming = self
            .services
            .workspace_hub
            .take_incoming_tabs(self.state.window_id);
        for transfer in incoming {
            self.adopt_detached_tab(transfer, window, cx);
        }
    }

    pub(super) fn adopt_detached_tab(
        &mut self,
        mut transfer: DetachedTabTransfer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if transfer.tabs.is_empty() {
            return;
        }

        // Cross-window split-drop: splice the incoming single tab/pane directly into the target
        // pane inside this window's active tab when split layouts are active and target pane exists.
        if let Some((target_pane_id, side)) = transfer.target_split
            && transfer.tabs.len() == 1
            && self.services.ui_extensions.has_workspace_layout()
            && let Some(active_id) = self
                .state
                .active_tab_ref()
                .filter(|t| !t.is_plugin_view() && t.layout.contains_pane(target_pane_id))
                .map(|t| t.id)
        {
            let mut entry = transfer.tabs.remove(0);
            let source_tab_id = entry.tab.id;
            let docked_focus = entry.tab.focused_pane;
            let leaves = entry.tab.terminal_leaves();
            let source_layout = entry.tab.layout;

            let splice_res =
                if let Some(active_tab) = self.state.tabs.iter_mut().find(|t| t.id == active_id) {
                    active_tab
                        .layout
                        .split_pane_with_subtree(target_pane_id, side, source_layout)
                } else {
                    Err(source_layout)
                };

            match splice_res {
                Ok(()) => {
                    if let Some(active_tab) = self.state.tabs.iter_mut().find(|t| t.id == active_id)
                    {
                        active_tab.focused_pane = docked_focus;
                    }
                    self.state.zoomed_pane = None;

                    let mut bundles = transfer.sessions;
                    for (sid, bundle) in &bundles {
                        self.state.sessions.insert(*sid, bundle.meta.clone());
                    }
                    for (pid, sid) in &leaves {
                        if let Some(bundle) = bundles.remove(sid) {
                            self.mount_adopted_pane(
                                active_id,
                                *pid,
                                *sid,
                                bundle,
                                *pid == docked_focus,
                                true,
                                window,
                                cx,
                            );
                        }
                    }

                    if let Some(provider) = self
                        .services
                        .plugin_host
                        .services()
                        .get::<Arc<dyn TabOrganizationProvider>>()
                    {
                        let carried_wm = transfer.tab_org.as_ref().and_then(|meta| {
                            meta.tab_watermarks
                                .iter()
                                .find_map(|(tid, wm)| (*tid == source_tab_id).then(|| wm.clone()))
                        });
                        let sids: Vec<SessionId> = leaves.iter().map(|(_, sid)| *sid).collect();
                        provider.adopt_split_sessions(active_id, &sids, carried_wm);
                    }

                    self.state.recompute_all_tab_progress();
                    self.sync_all_session_watermarks(cx);
                    self.sync_workspace_hub();
                    self.sync_all_pane_focus_and_visibility(cx);
                    self.sync_window_title(window);
                    self.sync_taskbar_progress(window);
                    self.layout.focus_handle.focus(window, cx);

                    let mut follow = VecDeque::new();
                    for (pid, sid) in leaves {
                        if let Some(prog) = self.state.sessions.get(&sid).and_then(|m| m.progress)
                            && prog.state != TerminalProgressState::Hidden
                        {
                            self.broadcast_host_event(
                                &HostEvent::TerminalProgressChanged {
                                    session_id: sid,
                                    pane_id: Some(pid),
                                    tab_id: Some(active_id),
                                    progress: prog,
                                },
                                &mut follow,
                                window,
                                cx,
                            );
                        }
                    }
                    self.broadcast_host_event(
                        &HostEvent::ActivePaneChanged(docked_focus),
                        &mut follow,
                        window,
                        cx,
                    );
                    if !follow.is_empty() {
                        self.dispatch_host_actions(follow.into(), window, cx);
                    }
                    window.activate_window();
                    self.schedule_workspace_state_save(window, cx);
                    self.bump_shared_ui_revision(cx);
                    cx.notify();
                    return;
                }
                Err(returned_layout) => {
                    // Target pane disappeared before adoption; restore entry and fall back to
                    // standard standalone-tab adoption so zero live sessions are lost.
                    entry.tab.layout = returned_layout;
                    transfer.tabs.insert(0, entry);
                }
            }
        }

        let insert_base = transfer
            .target_tab_id
            .and_then(|tid| self.state.tabs.iter().position(|t| t.id == tid))
            .map_or(self.state.tabs.len(), |idx| {
                if transfer.place_after {
                    (idx + 1).min(self.state.tabs.len())
                } else {
                    idx
                }
            });

        let mut bundles = transfer.sessions;
        for (sid, bundle) in &bundles {
            self.state.sessions.insert(*sid, bundle.meta.clone());
        }

        let target_active_id = transfer.active_tab_id;
        let mut opened_events = Vec::with_capacity(transfer.tabs.len());

        for (insert_idx, entry) in (insert_base..).zip(transfer.tabs) {
            let tab = entry.tab;
            let tab_id = tab.id;
            let is_active_tab = tab_id == target_active_id;
            let focused_pane = tab.focused_pane;
            let leaves = tab.terminal_leaves();
            if let Some(prog) = entry.progress {
                self.state.tab_progress.insert(tab_id, prog);
            }
            self.state
                .tabs
                .insert(insert_idx.min(self.state.tabs.len()), tab);

            let mut first_sid = None;
            for (pid, sid) in leaves {
                if let Some(bundle) = bundles.remove(&sid) {
                    if first_sid.is_none() {
                        first_sid = Some(sid);
                    }
                    self.mount_adopted_pane(
                        tab_id,
                        pid,
                        sid,
                        bundle,
                        is_active_tab && pid == focused_pane,
                        is_active_tab,
                        window,
                        cx,
                    );
                }
            }
            if let Some(sid) = first_sid {
                opened_events.push((tab_id, sid));
            }
        }

        self.state.set_active_tab(target_active_id);
        self.state.zoomed_pane = None;

        if let Some(tab_org_meta) = transfer.tab_org
            && let Some(provider) = self
                .services
                .plugin_host
                .services()
                .get::<Arc<dyn TabOrganizationProvider>>()
        {
            provider.apply_adopted_tab_metadata(tab_org_meta);
        }

        self.state.recompute_all_tab_progress();
        self.sync_all_session_watermarks(cx);
        self.sync_workspace_hub();
        self.sync_all_pane_focus_and_visibility(cx);
        self.sync_window_title(window);
        self.sync_taskbar_progress(window);
        self.layout.focus_handle.focus(window, cx);

        let mut follow = VecDeque::new();
        for (tab_id, sid) in opened_events {
            self.broadcast_host_event(
                &HostEvent::TabOpened {
                    tab_id,
                    session_id: sid,
                },
                &mut follow,
                window,
                cx,
            );
        }
        let mut adopted_progress: Vec<(TabId, PaneId, SessionId, TerminalProgressUpdate)> =
            Vec::new();
        for tab in &self.state.tabs {
            for (pid, sid) in tab.terminal_leaves() {
                if let Some(prog) = self.state.sessions.get(&sid).and_then(|m| m.progress)
                    && prog.state != TerminalProgressState::Hidden
                {
                    adopted_progress.push((tab.id, pid, sid, prog));
                }
            }
        }
        for (tab_id, pane_id, session_id, progress) in adopted_progress {
            self.broadcast_host_event(
                &HostEvent::TerminalProgressChanged {
                    session_id,
                    pane_id: Some(pane_id),
                    tab_id: Some(tab_id),
                    progress,
                },
                &mut follow,
                window,
                cx,
            );
        }
        self.broadcast_host_event(
            &HostEvent::ActiveTabChanged(target_active_id),
            &mut follow,
            window,
            cx,
        );
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
        window.activate_window();
        self.schedule_workspace_state_save(window, cx);
        self.bump_shared_ui_revision(cx);
        cx.notify();
    }
}
