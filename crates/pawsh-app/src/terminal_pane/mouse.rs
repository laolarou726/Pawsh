//! Mouse button routing, text/word/line/block selection, click-to-move-cursor,
//! hyperlink hover/activation, and terminal mouse-reporting forwarding for [`TerminalPaneView`].

use super::hyperlinks::{
    HoveredLink, format_link_target, is_link_activation_modifier, open_link_target,
};
use super::{TerminalPaneView, gpui_to_term_modifiers};
use crate::i18n::WorkbenchKey;
use gpui_kit::{
    ClipboardItem, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Window,
    point,
};
use pawsh_config::{ClickToMoveCursorMode, MiddleClickAction, RightClickAction};
use pawsh_core::{
    MouseButton as TermMouseButton, MouseEventKind, TerminalInputEvent, TerminalModeFlags,
    global_i18n,
};
use pawsh_term::link_at_cell;
use pawsh_ui::I18nUiExt;

/// Tracks an in-progress single left-click eligible to move the terminal cursor on mouse-up
/// when released on the same cell without dragging a text selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PendingClickCursorMove {
    pub(super) col: u16,
    pub(super) row: u16,
    pub(super) alt: bool,
    pub(super) moved: bool,
}

/// Returns `true` when a single left-click with `modifiers` is eligible for click-to-move-cursor
/// under the configured [`ClickToMoveCursorMode`].
#[inline]
#[must_use]
pub(super) fn click_to_move_cursor_eligible(
    mode: ClickToMoveCursorMode,
    click_count: usize,
    modifiers: gpui_kit::Modifiers,
) -> bool {
    if click_count > 1 || modifiers.shift || modifiers.control || modifiers.platform {
        return false;
    }
    match mode {
        ClickToMoveCursorMode::Off => false,
        ClickToMoveCursorMode::AltClick => modifiers.alt,
        ClickToMoveCursorMode::Click => true,
    }
}

impl TerminalPaneView {
    /// Returns the currently selected terminal text, if any.
    pub fn selected_text(&self) -> Option<String> {
        let worker = self.worker.as_ref()?;
        worker.with_engine(|engine| engine.selected_text())
    }

    /// Returns `true` when a non-empty text selection is active in this pane.
    pub fn has_selection(&self) -> bool {
        let Some(worker) = self.worker.as_ref() else {
            return false;
        };
        worker.with_engine(|engine| engine.has_selection())
    }

    /// Clears the active text selection, if any.
    pub fn clear_selection(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            let had = worker.with_engine(|engine| {
                let had = engine.has_selection();
                engine.clear_selection();
                had
            });
            if had {
                self.snapshot = worker.latest_snapshot();
                cx.notify();
            }
        }
    }

    /// Returns the active selected text (if non-empty) and clears the selection.
    pub fn copy_selection_and_clear(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let worker = self.worker.as_ref()?;
        let text = worker.with_engine(|engine| {
            let text = engine.selected_text();
            if text.as_ref().is_some_and(|s| !s.is_empty()) {
                engine.clear_selection();
            }
            text
        })?;
        if text.is_empty() {
            return None;
        }
        self.snapshot = worker.latest_snapshot();
        cx.notify();
        Some(text)
    }

    /// Selects all retained scrollback history and visible screen content.
    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = &self.worker {
            worker.select_all();
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    /// Selects the output text range (`C..D` mark span) of the last completed OSC 133 command
    /// block inside this terminal pane, expanding collapsed output and scrolling into view.
    pub fn select_last_output(
        &mut self,
        cx: &mut Context<Self>,
    ) -> pawsh_term::SelectOutputOutcome {
        let Some(worker) = &self.worker else {
            return pawsh_term::SelectOutputOutcome::NoCompletedCommand;
        };
        let outcome = worker.select_last_output();
        if matches!(outcome, pawsh_term::SelectOutputOutcome::Selected { .. }) {
            self.snapshot = worker.latest_snapshot();
            self.snap_scroll_to_snapshot();
            self.wake_scrollbar(cx);
            self.sync_workbench_overlays_if_changed(cx);
            self.emit_a11y_snapshot_if_active(cx);
            cx.notify();
        }
        outcome
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_click_cursor_move = None;
        let _ = self.close_context_menu(cx);
        (self.action_sink)(
            pawsh_plugin_api::HostAction::FocusPane(self.pane_id),
            window,
            cx,
        );
        (self.action_sink)(pawsh_plugin_api::HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        // Cmd+Click (macOS) / Ctrl+Click (Windows/Linux) opens OSC 8 links, bare URLs, or file paths.
        if is_link_activation_modifier(event.modifiers)
            && !self.is_in_scrollbar_zone(event.position)
            && !self.is_in_left_gutter_zone(event.position)
            && let Some(link) = link_at_cell(&self.snapshot, col as usize, row as usize)
        {
            let cwd = self.active_cwd();
            if let Err(err) = open_link_target(&link.target, cwd.as_deref()) {
                tracing::warn!(error = %err, target = %format_link_target(&link.target), "rejected or failed hyperlink open");
                let err_str = err.to_string();
                let msg = global_i18n()
                    .snapshot()
                    .fmt_shared(WorkbenchKey::pane_link_open_failed(err_str.as_str()));
                self.show_feedback_banner(msg, cx);
            }
            return;
        }

        // Lock-free atomic read of terminal mouse reporting flags (suppressed in Vi mode)!
        let in_vi = self.is_vi_mode();
        let mode = worker.mode_flags();
        let mouse_reporting = !in_vi
            && mode.intersects(
                TerminalModeFlags::MOUSE_REPORT_CLICK
                    | TerminalModeFlags::MOUSE_DRAG
                    | TerminalModeFlags::MOUSE_MOTION,
            )
            && !event.modifiers.shift;

        // Grabbing the right-edge overlay scrollbar drags scrollback directly without starting
        // a terminal text selection.
        if !mouse_reporting && self.is_in_scrollbar_zone(event.position) {
            self.scrollbar_dragging = true;
            self.scrollbar_hovered = true;
            self.wake_scrollbar(cx);
            self.scroll_to_scrollbar_y(event.position.y, cx);
            cx.notify();
            return;
        }

        // Freeze any in-flight smooth wheel coast immediately so text stays steady under selection.
        if !mouse_reporting && self.scroll_axis.animating {
            self.scroll_axis.snap(self.scroll_axis.current);
            self.scroll_wake_task = None;
            self.scroll_last_step_at = None;
        }

        if in_vi {
            let (state, matches) = worker.with_engine(|engine| {
                engine.vi_goto_viewport(col as usize, row as usize);
                (engine.vi_state(), engine.vi_search_matches_snapshot())
            });
            self.snapshot = worker.latest_snapshot();
            self.vi_state = state.active.then_some(state);
            self.vi_search_matches = matches;
            self.emit_a11y_snapshot_if_active(cx);
            cx.notify();
            return;
        }

        if mouse_reporting {
            let pixel = self.local_pixel_for_window_pos(event.position);
            self.reported_mouse_button = Some(TermMouseButton::Left);
            self.last_reported_mouse_cell = Some((col, row));
            self.last_reported_mouse_pixel = Some(pixel);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Left),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            self.send_input(&input, cx);
            return;
        }

        worker.with_engine(|engine| match event.click_count {
            0 | 1 => {
                if event.modifiers.alt {
                    engine.start_block_selection_at(col as usize, row as usize);
                } else {
                    engine.start_selection_at(col as usize, row as usize);
                }
            }
            2 => {
                engine.select_word(col as usize, row as usize);
            }
            _ => {
                engine.select_line(row as usize);
            }
        });

        // Keep dragging enabled for single, double (word), AND triple (line) clicks so users
        // can drag-extend word/line selections and `copy_on_select` fires on mouse-up.
        self.dragging_selection = true;
        self.last_drag_cell = Some((col, row));
        if !self.is_vi_mode()
            && self.hint_session.is_none()
            && self.pending_paste.is_none()
            && !self.is_in_left_gutter_zone(event.position)
            && click_to_move_cursor_eligible(
                self.terminal_settings.click_to_move_cursor,
                event.click_count,
                event.modifiers,
            )
        {
            self.pending_click_cursor_move = Some(PendingClickCursorMove {
                col,
                row,
                alt: event.modifiers.alt,
                moved: false,
            });
        }
        self.snapshot = worker.latest_snapshot();
        cx.notify();
    }

    fn open_context_menu_at_window_pos(
        &mut self,
        position: gpui_kit::Point<gpui_kit::Pixels>,
        col: u16,
        row: u16,
        cx: &mut Context<Self>,
    ) {
        let bounds = self.bounds_cell.get();
        let local = point(position.x - bounds.origin.x, position.y - bounds.origin.y);
        let link = (!self.is_in_left_gutter_zone(position))
            .then(|| link_at_cell(&self.snapshot, col as usize, row as usize))
            .flatten();
        self.open_context_menu(local, link, cx);
    }

    pub(super) fn on_right_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_click_cursor_move = None;
        (self.action_sink)(
            pawsh_plugin_api::HostAction::FocusPane(self.pane_id),
            window,
            cx,
        );
        (self.action_sink)(pawsh_plugin_api::HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        let mode = worker.mode_flags();
        let mouse_reporting = !self.is_vi_mode()
            && mode.intersects(
                TerminalModeFlags::MOUSE_REPORT_CLICK
                    | TerminalModeFlags::MOUSE_DRAG
                    | TerminalModeFlags::MOUSE_MOTION,
            )
            && !event.modifiers.shift;

        if mouse_reporting {
            let _ = self.close_context_menu(cx);
            let pixel = self.local_pixel_for_window_pos(event.position);
            self.reported_mouse_button = Some(TermMouseButton::Right);
            self.last_reported_mouse_cell = Some((col, row));
            self.last_reported_mouse_pixel = Some(pixel);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Right),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            self.send_input(&input, cx);
            return;
        }

        match self.terminal_settings.right_click_action {
            RightClickAction::ContextMenu => {
                self.open_context_menu_at_window_pos(event.position, col, row, cx);
            }
            RightClickAction::QuickCopyPaste => {
                let _ = self.close_context_menu(cx);
                if let Some(text) = self.copy_selection_and_clear(cx) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                } else if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    self.paste_text(text, cx);
                }
            }
            RightClickAction::Paste => {
                let _ = self.close_context_menu(cx);
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    self.paste_text(text, cx);
                }
            }
        }
    }

    pub(super) fn on_middle_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_click_cursor_move = None;
        (self.action_sink)(
            pawsh_plugin_api::HostAction::FocusPane(self.pane_id),
            window,
            cx,
        );
        (self.action_sink)(pawsh_plugin_api::HostAction::ClosePopover, window, cx);

        let (col, row) = self.local_cell_for_window_pos(event.position);
        let Some(worker) = self.worker.clone() else {
            return;
        };

        let mode = worker.mode_flags();
        let mouse_reporting = !self.is_vi_mode()
            && mode.intersects(
                TerminalModeFlags::MOUSE_REPORT_CLICK
                    | TerminalModeFlags::MOUSE_DRAG
                    | TerminalModeFlags::MOUSE_MOTION,
            )
            && !event.modifiers.shift;

        if mouse_reporting {
            let _ = self.close_context_menu(cx);
            let pixel = self.local_pixel_for_window_pos(event.position);
            self.reported_mouse_button = Some(TermMouseButton::Middle);
            self.last_reported_mouse_cell = Some((col, row));
            self.last_reported_mouse_pixel = Some(pixel);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Press,
                button: Some(TermMouseButton::Middle),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            self.send_input(&input, cx);
            return;
        }

        match self.terminal_settings.middle_click_action {
            MiddleClickAction::Off => {
                let _ = self.close_context_menu(cx);
            }
            MiddleClickAction::Paste => {
                let _ = self.close_context_menu(cx);
                if let Some(item) = cx.read_from_clipboard()
                    && let Some(text) = item.text()
                    && !text.is_empty()
                {
                    self.paste_text(text, cx);
                }
            }
            MiddleClickAction::ContextMenu => {
                self.open_context_menu_at_window_pos(event.position, col, row, cx);
            }
        }
    }

    pub(super) fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.scrollbar_dragging {
            if event.pressed_button == Some(MouseButton::Left) {
                self.scroll_to_scrollbar_y(event.position.y, cx);
            } else {
                self.scrollbar_dragging = false;
                self.wake_scrollbar(cx);
                cx.notify();
            }
            return;
        }

        // Forward terminal mouse drag / motion events when mouse reporting is active.
        if let Some(worker) = self.worker.clone() {
            let mode = worker.mode_flags();
            let pixel_mode = mode.contains(TerminalModeFlags::SGR_PIXEL_MOUSE);
            if let Some(btn) = self.reported_mouse_button {
                if mode.intersects(TerminalModeFlags::MOUSE_DRAG | TerminalModeFlags::MOUSE_MOTION)
                {
                    let cell = self.local_cell_for_window_pos(event.position);
                    let pixel = self.local_pixel_for_window_pos(event.position);
                    let changed = if pixel_mode {
                        self.last_reported_mouse_pixel != Some(pixel)
                    } else {
                        self.last_reported_mouse_cell != Some(cell)
                    };
                    if changed {
                        self.last_reported_mouse_cell = Some(cell);
                        self.last_reported_mouse_pixel = Some(pixel);
                        let input = TerminalInputEvent::Mouse {
                            kind: MouseEventKind::Drag,
                            button: Some(btn),
                            col: cell.0,
                            row: cell.1,
                            modifiers: gpui_to_term_modifiers(event.modifiers),
                            pixel: Some(pixel),
                        };
                        self.send_input(&input, cx);
                    }
                }
                return;
            }
            if !self.dragging_selection
                && !self.is_vi_mode()
                && !event.modifiers.shift
                && mode.contains(TerminalModeFlags::MOUSE_MOTION)
            {
                let cell = self.local_cell_for_window_pos(event.position);
                let pixel = self.local_pixel_for_window_pos(event.position);
                let changed = if pixel_mode {
                    self.last_reported_mouse_pixel != Some(pixel)
                } else {
                    self.last_reported_mouse_cell != Some(cell)
                };
                if changed {
                    self.last_reported_mouse_cell = Some(cell);
                    self.last_reported_mouse_pixel = Some(pixel);
                    let input = TerminalInputEvent::Mouse {
                        kind: MouseEventKind::Move,
                        button: None,
                        col: cell.0,
                        row: cell.1,
                        modifiers: gpui_to_term_modifiers(event.modifiers),
                        pixel: Some(pixel),
                    };
                    self.send_input(&input, cx);
                }
            }
        }

        if !self.dragging_selection {
            let mut dirty = false;
            let hovered = self.is_in_scrollbar_zone(event.position);
            if hovered != self.scrollbar_hovered {
                self.scrollbar_hovered = hovered;
                self.sync_scrollbar_targets(cx);
                dirty = true;
            }

            // Track hovered clickable hyperlink cell span (cached per cell + modifier to stay O(0) on intra-cell moves).
            let mod_active = is_link_activation_modifier(event.modifiers);
            if hovered || self.is_in_left_gutter_zone(event.position) {
                if self.hovered_link.take().is_some() {
                    self.last_hover_cell = None;
                    self.emit_a11y_snapshot_if_active(cx);
                    dirty = true;
                }
            } else {
                let cell = self.local_cell_for_window_pos(event.position);
                if self.last_hover_cell != Some(cell) || self.last_hover_mod != mod_active {
                    self.last_hover_cell = Some(cell);
                    self.last_hover_mod = mod_active;
                    let next_hover = link_at_cell(&self.snapshot, cell.0 as usize, cell.1 as usize)
                        .map(|link| {
                            let display_target = format_link_target(&link.target);
                            HoveredLink {
                                link,
                                display_target,
                                modifier_active: mod_active,
                            }
                        });
                    if self.hovered_link != next_hover {
                        self.hovered_link = next_hover;
                        self.emit_a11y_snapshot_if_active(cx);
                        dirty = true;
                    }
                }
            }

            if dirty {
                cx.notify();
            }
            return;
        }

        if event.pressed_button != Some(MouseButton::Left) {
            return;
        }

        // Auto-scroll scrollback when dragging selection past the top or bottom pane edges.
        let bounds = self.bounds_cell.get();
        let padding = self.theme.surface_style.terminal_padding;
        let top_edge = f32::from(bounds.origin.y) + padding;
        let bottom_edge = f32::from(bounds.origin.y) + f32::from(bounds.size.height) - padding;
        let py = f32::from(event.position.y);
        let desired_dir = if !self.in_alt_screen() && py < top_edge {
            1
        } else if !self.in_alt_screen() && py > bottom_edge {
            -1
        } else {
            0
        };
        self.set_drag_autoscroll(desired_dir, cx);

        let cell = self.local_cell_for_window_pos(event.position);
        if self.last_drag_cell == Some(cell) {
            return;
        }
        self.last_drag_cell = Some(cell);
        if let Some(pending) = &mut self.pending_click_cursor_move {
            pending.moved = true;
        }

        if let Some(worker) = &self.worker {
            worker.with_engine(|engine| {
                engine.update_selection_at(cell.0 as usize, cell.1 as usize);
            });
            self.snapshot = worker.latest_snapshot();
            cx.notify();
        }
    }

    pub(super) fn finish_selection(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        if self.drag_autoscroll_dir != 0 || self.drag_autoscroll_task.is_some() {
            self.drag_autoscroll_dir = 0;
            self.drag_autoscroll_task = None;
        }
        if self.scrollbar_dragging {
            self.scrollbar_dragging = false;
            if self.smooth_scrolling_active() {
                let max_history = self.snapshot.history_size as f32;
                let (pos_eps, vel_eps) = self.scroll_line_epsilons();
                let rounded = self.scroll_axis.current.round().clamp(0.0, max_history);
                self.scroll_axis
                    .set_target(rounded, 0.0, max_history, pos_eps, vel_eps);
                if self.scroll_axis.animating {
                    self.scroll_last_step_at = Some(cx.background_executor().now());
                }
            }
            self.wake_scrollbar(cx);
            changed = true;
        }
        if self.dragging_selection {
            self.dragging_selection = false;
            self.last_drag_cell = None;
            if self.terminal_settings.copy_on_select
                && let Some(text) = self.selected_text()
                && !text.is_empty()
            {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn try_move_cursor_to_click(
        &mut self,
        col: u16,
        row: u16,
        explicit_alt: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.is_vi_mode()
            || self.hint_session.is_some()
            || self.pending_paste.is_some()
            || self.has_selection()
        {
            return false;
        }
        let Some(worker) = self.worker.clone() else {
            return false;
        };
        let Some(bytes) =
            worker.encode_click_cursor_move(usize::from(col), usize::from(row), explicit_alt)
        else {
            return false;
        };
        worker.with_engine(pawsh_term::TerminalEngine::clear_selection);
        self.snapshot = worker.latest_snapshot();
        self.send_input_raw(&TerminalInputEvent::RawBytes(bytes), cx);
        cx.notify();
        true
    }

    pub(super) fn on_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending_click = self.pending_click_cursor_move.take();
        if self.reported_mouse_button == Some(TermMouseButton::Left) {
            self.reported_mouse_button = None;
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let pixel = self.local_pixel_for_window_pos(event.position);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Release,
                button: Some(TermMouseButton::Left),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            self.send_input(&input, cx);
        }
        self.finish_selection(cx);
        if let Some(click) = pending_click
            && !click.moved
            && self.local_cell_for_window_pos(event.position) == (click.col, click.row)
        {
            let _ = self.try_move_cursor_to_click(click.col, click.row, click.alt, cx);
        }
    }

    pub(super) fn on_aux_mouse_up(
        &mut self,
        expected: TermMouseButton,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        if self.reported_mouse_button == Some(expected) {
            self.reported_mouse_button = None;
            let (col, row) = self.local_cell_for_window_pos(event.position);
            let pixel = self.local_pixel_for_window_pos(event.position);
            let input = TerminalInputEvent::Mouse {
                kind: MouseEventKind::Release,
                button: Some(expected),
                col,
                row,
                modifiers: gpui_to_term_modifiers(event.modifiers),
                pixel: Some(pixel),
            };
            self.send_input(&input, cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn simulate_left_click_for_test(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.on_mouse_down(&MouseDownEvent::default(), window, cx);
    }
}
