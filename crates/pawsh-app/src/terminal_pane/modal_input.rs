//! In-pane interactive modal/mode input and overlay rendering:
//! - Vi / Copy Mode navigation, search, and yanking
//! - Quick Select Hints overlay & activation
//! - Multi-line Paste Guard confirmation & inline editor
//! - OSC 52 clipboard-read confirmation banner
//! - Hovered link tooltip & transient feedback pills

use super::a11y_sync::PaneA11yEvent;
use super::hyperlinks::{HoveredLink, open_link_target};
use super::modes::{format_vi_position_label, hint_match_to_openable_target, vi_mode_pill_label};
use super::paste_guard::PendingPastePrompt;
use super::{MAX_PENDING_CLIPBOARD_LOADS, TerminalPaneView};
use crate::i18n::WorkbenchKey;
use gpui_kit::{
    ClipboardItem, Context, FontWeight, InteractiveElement, IntoElement, MouseButton,
    MouseDownEvent, ParentElement, SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_components::{Badge, Button, ButtonVariant, ControlSize, Tone};
use pawsh_config::ClipboardReadPolicy;
use pawsh_core::{
    ClipboardLoadRequest, KeyCode, KeyEventKind, Modifiers as TermModifiers, RgbColor,
    TerminalInputEvent, TerminalKeyEvent, TerminalProtocolEvent, global_i18n,
};
use pawsh_motion::SmoothScrollExt;
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_term::{
    HintInputOutcome, HintMatch, HintScanConfig, HintSession, ViKeyOutcome, ViModeState,
    ViSelectionMode, scan_viewport_hints,
};
use pawsh_ui::{I18nUiExt, IconName, WhenExt, render_icon, rgb_to_hsla, ui_rem};

/// Resolves a [`TerminalKeyEvent`] into the `(KeyCode, Modifiers)` expected by
/// `TerminalEngine::vi_handle_key`, preserving shifted punctuation (`$`, `^`, `?`, `_`, etc.)
/// and associated single-character text emitted by `keystroke_to_terminal_key_event`.
#[must_use]
pub(super) fn resolve_vi_key_event(ev: &TerminalKeyEvent) -> (KeyCode, TermModifiers) {
    if !ev
        .modifiers
        .intersects(TermModifiers::CTRL | TermModifiers::ALT | TermModifiers::SUPER)
        && let KeyCode::Char(base_ch) = ev.code
    {
        let single_text_char = ev.text.as_deref().and_then(|t| {
            let mut chars = t.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if !ch.is_control() => Some(ch),
                _ => None,
            }
        });
        let resolved_ch = if ev.modifiers.contains(TermModifiers::SHIFT) {
            ev.shifted_key.or(single_text_char).unwrap_or_else(|| {
                if base_ch.is_ascii_lowercase() {
                    base_ch.to_ascii_uppercase()
                } else {
                    base_ch
                }
            })
        } else {
            single_text_char.unwrap_or(base_ch)
        };
        return (
            KeyCode::Char(resolved_ch),
            ev.modifiers.difference(TermModifiers::SHIFT),
        );
    }
    (ev.code, ev.modifiers)
}

impl TerminalPaneView {
    /// Returns `true` when the multi-line paste confirmation modal's inline editor is active.
    #[inline]
    #[must_use]
    pub fn is_paste_editing(&self) -> bool {
        self.pending_paste.as_ref().is_some_and(|p| p.editing)
    }

    /// Returns `(line_count, char_count)` when a multi-line paste confirmation modal is open.
    #[inline]
    #[must_use]
    pub fn pending_paste_metrics(&self) -> Option<(usize, usize)> {
        self.pending_paste
            .as_ref()
            .map(|p| (p.line_count, p.text.chars().count()))
    }

    /// Handles a typed [`TerminalProtocolEvent`] delivered for this pane's session.
    ///
    /// Returns `true` if handled directly by this pane (e.g. `ClipboardLoad`).
    pub fn handle_protocol_event(
        &mut self,
        event: &TerminalProtocolEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if let TerminalProtocolEvent::ClipboardLoad(req) = event {
            self.handle_clipboard_load_request(req.clone(), cx);
            true
        } else {
            false
        }
    }

    /// Enforces `TerminalSettings.clipboard_read_policy` for an incoming OSC 52 clipboard read query.
    pub fn handle_clipboard_load_request(
        &mut self,
        request: ClipboardLoadRequest,
        cx: &mut Context<Self>,
    ) {
        match self.terminal_settings.clipboard_read_policy {
            ClipboardReadPolicy::Disabled => {
                tracing::debug!(
                    session_id = %self.session_id,
                    request_id = request.id,
                    target = ?request.target,
                    "dropped OSC 52 clipboard read request (clipboard_read_policy = disabled)"
                );
            }
            ClipboardReadPolicy::Allow => {
                let text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .unwrap_or_default();
                if let Some(worker) = &self.worker {
                    worker.respond_clipboard_load(&request, &text);
                }
            }
            ClipboardReadPolicy::Prompt => {
                if self.pending_clipboard_loads.len() >= MAX_PENDING_CLIPBOARD_LOADS {
                    self.pending_clipboard_loads.pop_front();
                }
                self.pending_clipboard_loads.push_back(request);
                cx.notify();
            }
        }
    }

    /// Returns `true` when an OSC 52 clipboard-read confirmation prompt is awaiting user approval.
    #[inline]
    #[must_use]
    pub fn has_pending_clipboard_load(&self) -> bool {
        !self.pending_clipboard_loads.is_empty()
    }

    /// Approves the oldest queued OSC 52 clipboard-read prompt once and sends clipboard text to PTY.
    pub fn approve_pending_clipboard_load(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.pending_clipboard_loads.pop_front() else {
            return false;
        };
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        if let Some(worker) = &self.worker {
            worker.respond_clipboard_load(&request, &text);
        }
        cx.notify();
        true
    }

    /// Denies and discards the oldest queued OSC 52 clipboard-read prompt.
    pub fn deny_pending_clipboard_load(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(request) = self.pending_clipboard_loads.pop_front() else {
            return false;
        };
        tracing::debug!(
            session_id = %self.session_id,
            request_id = request.id,
            "user denied OSC 52 clipboard read request"
        );
        cx.notify();
        true
    }

    /// Synchronizes which button inside the in-pane multi-line paste confirmation modal holds
    /// keyboard focus so visible WCAG focus rings track `Tab` / `Shift+Tab` traversal.
    pub fn set_paste_focused_a11y_node(
        &mut self,
        node: Option<pawsh_ui::a11y::A11yNodeId>,
        cx: &mut Context<Self>,
    ) {
        if self.paste_focused_a11y_node != node {
            self.paste_focused_a11y_node = node;
            cx.notify();
        }
    }

    /// Returns `true` when a multi-line paste confirmation modal is currently displayed.
    #[inline]
    #[must_use]
    pub fn has_pending_paste(&self) -> bool {
        self.pending_paste.is_some()
    }

    /// Confirms and forwards the pending multi-line paste verbatim to the PTY.
    pub fn confirm_pending_paste(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.pending_paste.take() else {
            return false;
        };
        if !prompt.text.is_empty() {
            self.send_input_raw(&TerminalInputEvent::Paste(prompt.text), cx);
        }
        self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
        true
    }

    /// Confirms and forwards the pending multi-line paste joined cleanly onto a single line.
    pub fn confirm_pending_paste_single_line(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.pending_paste.take() else {
            return false;
        };
        let single = prompt.single_line_text();
        if !single.is_empty() {
            self.send_input_raw(&TerminalInputEvent::Paste(single), cx);
        }
        self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
        true
    }

    /// Cancels and discards the pending multi-line paste modal without writing to the PTY.
    pub fn cancel_pending_paste(&mut self, cx: &mut Context<Self>) -> bool {
        if self.pending_paste.take().is_some() {
            self.emit_a11y_event(PaneA11yEvent::PasteConfirmClosed, cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
            true
        } else {
            false
        }
    }

    /// Returns `true` when Vi / Copy Mode is active in this pane.
    #[inline]
    #[must_use]
    pub fn is_vi_mode(&self) -> bool {
        self.vi_state.as_ref().is_some_and(|s| s.active)
            || self
                .worker
                .as_ref()
                .is_some_and(SessionWorkerHandle::is_vi_mode)
    }

    /// Enters Vi / Copy Mode on this pane.
    pub fn enter_vi_mode(&mut self, cx: &mut Context<Self>) {
        let Some(worker) = self.worker.clone() else {
            return;
        };
        self.hint_session = None;
        let _ = self.close_context_menu(cx);
        let state = worker.with_engine(|engine| {
            engine.enter_vi_mode();
            engine.vi_state()
        });
        self.snapshot = worker.latest_snapshot();
        self.vi_state = Some(state);
        self.vi_search_status = None;
        self.vi_search_matches = None;
        self.snap_scroll_to_snapshot();
        self.wake_scrollbar(cx);
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
    }

    /// Exits Vi / Copy Mode on this pane.
    pub fn exit_vi_mode(&mut self, cx: &mut Context<Self>) {
        if let Some(worker) = self.worker.clone() {
            worker.exit_vi_mode();
            self.snapshot = worker.latest_snapshot();
        }
        self.vi_state = None;
        self.vi_search_status = None;
        self.vi_search_matches = None;
        self.snap_scroll_to_snapshot();
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
    }

    /// Refreshes cached Vi cursor, selection, and search highlight state atomically from the
    /// engine (used after external scrollback moves or live background PTY output).
    pub(super) fn refresh_vi_state_from_worker(&mut self) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        if !self.is_vi_mode() {
            return;
        }
        let (state, matches) =
            worker.with_engine(|engine| (engine.vi_state(), engine.vi_search_matches_snapshot()));
        if state.active {
            self.vi_search_matches = matches;
            if state.search_query.is_empty() {
                self.vi_search_status = None;
            } else if self.vi_search_status.is_some() {
                self.vi_search_status =
                    Some((state.search_match_count > 0, state.search_match_count));
            }
            self.vi_state = Some(state);
        } else {
            self.vi_state = None;
            self.vi_search_status = None;
            self.vi_search_matches = None;
        }
    }

    /// Toggles Vi / Copy Mode and returns the resulting active state.
    pub fn toggle_vi_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_vi_mode() {
            self.exit_vi_mode(cx);
            false
        } else {
            self.enter_vi_mode(cx);
            self.is_vi_mode()
        }
    }

    /// Returns `true` when Quick Select / Hints overlay mode is active in this pane.
    #[inline]
    #[must_use]
    pub fn is_hints_mode(&self) -> bool {
        self.hint_session.is_some()
    }

    /// Scans the visible viewport for URLs/IPs/paths/SHAs/UUIDs and activates Quick Select / Hints mode.
    pub fn enter_hints_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_vi_mode() {
            self.exit_vi_mode(cx);
        }
        let _ = self.close_context_menu(cx);
        let hints =
            scan_viewport_hints(&self.snapshot, &HintScanConfig::default()).unwrap_or_default();
        if hints.is_empty() {
            let msg = global_i18n()
                .snapshot()
                .msg_shared(WorkbenchKey::PaneHintsNoneInViewport);
            self.show_feedback_banner(msg, cx);
            return false;
        }
        self.hint_session = Some(HintSession::new(hints));
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        self.sync_workbench_overlays_if_changed(cx);
        cx.notify();
        true
    }

    /// Exits Quick Select / Hints overlay mode.
    pub fn exit_hints_mode(&mut self, cx: &mut Context<Self>) {
        if self.hint_session.take().is_some() {
            self.last_a11y_sync_fp = 0;
            self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
            self.sync_workbench_overlays_if_changed(cx);
            cx.notify();
        }
    }

    /// Toggles Quick Select / Hints overlay mode and returns whether it is now active.
    pub fn toggle_hints_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if self.hint_session.is_some() {
            self.exit_hints_mode(cx);
            false
        } else {
            self.enter_hints_mode(cx)
        }
    }

    pub(super) fn activate_hint_match(
        &mut self,
        hint: &HintMatch,
        open_if_link: bool,
        cx: &mut Context<Self>,
    ) {
        self.hint_session = None;
        self.last_a11y_sync_fp = 0;
        self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
        let i18n = global_i18n().snapshot();
        if open_if_link && let Some(target) = hint_match_to_openable_target(hint) {
            let cwd = self.active_cwd();
            match open_link_target(&target, cwd.as_deref()) {
                Ok(()) => {
                    let msg = i18n.fmt_shared(WorkbenchKey::pane_hints_opened(hint.text.as_str()));
                    self.show_feedback_banner(msg, cx);
                    return;
                }
                Err(err) => {
                    tracing::warn!(error = %err, text = %hint.text, "failed to open hint link");
                }
            }
        }
        cx.write_to_clipboard(ClipboardItem::new_string(hint.text.clone()));
        let msg = i18n.fmt_shared(WorkbenchKey::pane_hints_copied(hint.text.as_str()));
        self.show_feedback_banner(msg, cx);
    }

    pub(super) fn active_cwd(&self) -> Option<String> {
        self.snapshot
            .cwd
            .as_deref()
            .map(str::to_string)
            .or_else(|| self.worker.as_ref().and_then(SessionWorkerHandle::cwd))
    }

    pub(super) fn dispatch_vi_key(
        &mut self,
        code: KeyCode,
        mods: TermModifiers,
        cx: &mut Context<Self>,
    ) {
        let Some(worker) = self.worker.clone() else {
            return;
        };
        let (outcome, state, search_matches) = worker.with_engine(|engine| {
            let outcome = engine.vi_handle_key(code, mods);
            let state = engine.vi_state();
            let matches = engine.vi_search_matches_snapshot();
            (outcome, state, matches)
        });
        let prev_offset = self.snapshot.display_offset;
        self.snapshot = worker.latest_snapshot();
        let scrolled = self.snapshot.display_offset != prev_offset;
        self.snap_scroll_to_snapshot();
        if scrolled {
            self.wake_scrollbar(cx);
        }
        match outcome {
            ViKeyOutcome::Yanked(text) => {
                self.vi_state = None;
                self.vi_search_status = None;
                self.vi_search_matches = None;
                self.last_a11y_sync_fp = 0;
                self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
                self.sync_workbench_overlays_if_changed(cx);
                if text.is_empty() {
                    cx.notify();
                } else {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    let msg = global_i18n()
                        .snapshot()
                        .msg_shared(WorkbenchKey::PaneViYankedBanner);
                    self.show_feedback_banner(msg, cx);
                }
            }
            ViKeyOutcome::Exited => {
                self.vi_state = None;
                self.vi_search_status = None;
                self.vi_search_matches = None;
                self.last_a11y_sync_fp = 0;
                self.emit_a11y_event(PaneA11yEvent::ModeTransition, cx);
                self.sync_workbench_overlays_if_changed(cx);
                cx.notify();
            }
            ViKeyOutcome::SearchPromptOpened(_) => {
                self.vi_state = Some(state);
                self.vi_search_status = None;
                self.vi_search_matches = search_matches;
                self.sync_workbench_overlays_if_changed(cx);
                self.emit_a11y_snapshot_if_active(cx);
                cx.notify();
            }
            ViKeyOutcome::SearchExecuted { found, match_count } => {
                self.vi_state = Some(state);
                self.vi_search_status = Some((found, match_count));
                self.vi_search_matches = search_matches;
                self.sync_workbench_overlays_if_changed(cx);
                self.emit_a11y_snapshot_if_active(cx);
                cx.notify();
            }
            ViKeyOutcome::Handled | ViKeyOutcome::Ignored => {
                if state.active {
                    self.vi_search_matches = search_matches;
                    if state.search_query.is_empty() {
                        self.vi_search_status = None;
                    }
                    self.vi_state = Some(state);
                } else {
                    self.vi_state = None;
                    self.vi_search_status = None;
                    self.vi_search_matches = None;
                }
                self.sync_workbench_overlays_if_changed(cx);
                self.emit_a11y_snapshot_if_active(cx);
                cx.notify();
            }
        }
    }

    pub(super) fn dispatch_hints_input(
        &mut self,
        event: &TerminalInputEvent,
        cx: &mut Context<Self>,
    ) {
        match event {
            TerminalInputEvent::Text(text) => {
                for ch in text.chars() {
                    if ch == '\x1b' {
                        self.exit_hints_mode(cx);
                        return;
                    }
                    let shift_held = ch.is_ascii_uppercase();
                    let outcome = self.hint_session.as_mut().map(|s| s.push_char(ch));
                    match outcome {
                        Some(HintInputOutcome::Matched(hint)) => {
                            self.activate_hint_match(&hint, shift_held, cx);
                            return;
                        }
                        Some(HintInputOutcome::Narrowed(_) | HintInputOutcome::NoMatch) => {
                            cx.notify();
                        }
                        None => return,
                    }
                }
            }
            TerminalInputEvent::Key { code, modifiers } => {
                self.dispatch_hints_key(*code, *modifiers, cx);
            }
            TerminalInputEvent::KeyEvent(ev) if ev.kind != KeyEventKind::Release => {
                self.dispatch_hints_key(ev.code, ev.modifiers, cx);
            }
            _ => {}
        }
    }

    fn dispatch_hints_key(&mut self, code: KeyCode, mods: TermModifiers, cx: &mut Context<Self>) {
        match code {
            KeyCode::Escape => self.exit_hints_mode(cx),
            KeyCode::Backspace => {
                if let Some(session) = &mut self.hint_session {
                    session.pop_char();
                    cx.notify();
                }
            }
            KeyCode::Char(ch) if !mods.intersects(TermModifiers::CTRL | TermModifiers::ALT) => {
                let shift_held = mods.contains(TermModifiers::SHIFT) || ch.is_ascii_uppercase();
                let outcome = self.hint_session.as_mut().map(|s| s.push_char(ch));
                match outcome {
                    Some(HintInputOutcome::Matched(hint)) => {
                        self.activate_hint_match(&hint, shift_held, cx);
                    }
                    Some(HintInputOutcome::Narrowed(_) | HintInputOutcome::NoMatch) => {
                        cx.notify();
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    pub(super) fn dispatch_paste_modal_input(
        &mut self,
        event: &TerminalInputEvent,
        cx: &mut Context<Self>,
    ) {
        let editing = self.pending_paste.as_ref().is_some_and(|p| p.editing);
        match event {
            TerminalInputEvent::Text(text) => {
                if editing && let Some(prompt) = &mut self.pending_paste {
                    prompt.push_str(text);
                    cx.notify();
                }
            }
            TerminalInputEvent::Key { code, modifiers } => {
                self.dispatch_paste_modal_key(*code, *modifiers, None, None, cx);
            }
            TerminalInputEvent::KeyEvent(ev) if ev.kind != KeyEventKind::Release => {
                self.dispatch_paste_modal_key(
                    ev.code,
                    ev.modifiers,
                    ev.shifted_key,
                    ev.text.as_deref(),
                    cx,
                );
            }
            _ => {}
        }
    }

    fn dispatch_paste_modal_key(
        &mut self,
        code: KeyCode,
        mods: TermModifiers,
        shifted_key: Option<char>,
        text: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let editing = self.pending_paste.as_ref().is_some_and(|p| p.editing);
        match code {
            KeyCode::Escape => {
                self.cancel_pending_paste(cx);
            }
            KeyCode::Enter if !editing || mods.contains(TermModifiers::CTRL) => {
                self.confirm_pending_paste(cx);
            }
            KeyCode::Enter if editing => {
                if let Some(prompt) = &mut self.pending_paste {
                    prompt.push_str("\n");
                    cx.notify();
                }
            }
            KeyCode::Backspace if editing => {
                if let Some(prompt) = &mut self.pending_paste
                    && prompt.pop_char()
                {
                    cx.notify();
                }
            }
            KeyCode::Char(ch)
                if editing
                    && !mods.intersects(
                        TermModifiers::CTRL | TermModifiers::ALT | TermModifiers::SUPER,
                    ) =>
            {
                if let Some(text) = text
                    && !text.is_empty()
                    && !text.chars().any(char::is_control)
                {
                    if let Some(prompt) = &mut self.pending_paste {
                        prompt.push_str(text);
                        cx.notify();
                    }
                } else {
                    let resolved = if mods.contains(TermModifiers::SHIFT) {
                        shifted_key.unwrap_or_else(|| {
                            if ch.is_ascii_lowercase() {
                                ch.to_ascii_uppercase()
                            } else {
                                ch
                            }
                        })
                    } else {
                        ch
                    };
                    if !resolved.is_control()
                        && let Some(prompt) = &mut self.pending_paste
                    {
                        let mut buf = [0u8; 4];
                        prompt.push_str(resolved.encode_utf8(&mut buf));
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn render_hovered_link_tooltip(
        &self,
        hovered: &HoveredLink,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let hint = i18n.msg_shared(if hovered.modifier_active {
            WorkbenchKey::PaneLinkHintClickOpen
        } else {
            WorkbenchKey::PaneLinkHintModClickOpen
        });
        let bounds = self.bounds_cell.get();
        let pane_h = f32::from(bounds.size.height);
        let metrics = self.current_metrics();
        let padding = theme.surface_style.terminal_padding;
        let link_y = padding + hovered.link.row as f32 * metrics.line_height;
        // Anchor at bottom-left unless the hovered link sits near the bottom edge.
        let place_top = pane_h > 80.0 && link_y > pane_h - 56.0;

        let pill = div()
            .max_w(ui_rem(460.0))
            .overflow_hidden()
            .px(ui_rem(8.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(6.0))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(if hovered.modifier_active {
                theme.accent
            } else {
                ct.border_overlay
            })
            .shadow(ct.popover_shadow(&self.motion))
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(hovered.display_target.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if hovered.modifier_active {
                        theme.accent
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .child(hint),
            );

        let right_inset = self.minimap_right_inset_px();
        let mut wrapper = div()
            .absolute()
            .left(px(10.0))
            .right(px(10.0 + right_inset))
            .flex();
        if place_top {
            wrapper = wrapper.top(px(8.0));
        } else {
            wrapper = wrapper.bottom(px(8.0));
        }
        wrapper.child(pill).into_any_element()
    }

    pub(super) fn render_osc52_prompt_banner(
        &self,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let queued = self.pending_clipboard_loads.len();

        let weak_allow = cx.weak_entity();
        let allow_btn = Button::new(
            ("osc52-allow", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PaneOsc52AllowOnce),
            ct,
        )
        .variant(ButtonVariant::Primary)
        .size(ControlSize::Xs)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_allow.update(cx, |this, cx| {
                let _ = this.approve_pending_clipboard_load(cx);
            });
        });

        let weak_deny = cx.weak_entity();
        let deny_btn = Button::new(
            ("osc52-deny", self.pane_id.as_u64()),
            i18n.msg_shared(WorkbenchKey::PaneOsc52Deny),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Xs)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_deny.update(cx, |this, cx| {
                let _ = this.deny_pending_clipboard_load(cx);
            });
        });

        let mut title_row = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(render_icon(IconName::ShieldAlert, 13.0, ct.warning))
            .child(
                div()
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(i18n.msg_shared(WorkbenchKey::PaneOsc52Title)),
            );
        if queued > 1 {
            title_row = title_row.child(Badge::new(format!("+{queued}"), ct).tone(Tone::Warning));
        }

        let right_inset = self.minimap_right_inset_px();
        div()
            .absolute()
            .top(px(10.0))
            .left(px(12.0))
            .right(px(12.0 + right_inset))
            .flex()
            .justify_center()
            .child(
                div()
                    .id(("osc52-prompt-banner", self.pane_id.as_u64()))
                    .w_full()
                    .max_w(ui_rem(520.0))
                    .px(ui_rem(12.0))
                    .py(ui_rem(9.0))
                    .rounded(ui_rem(ct.radius_md))
                    .bg(ct.popover_bg)
                    .border_1()
                    .border_color(ct.warning)
                    .shadow(ct.popover_shadow(&self.motion))
                    .occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(12.0))
                    .child(div().flex_1().min_w(px(0.0)).child(title_row))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(deny_btn)
                            .child(allow_btn),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn render_paste_guard_modal(
        &self,
        prompt: &PendingPastePrompt,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let line_badge =
            i18n.fmt_shared(WorkbenchKey::pane_paste_guard_line_count(prompt.line_count));
        let accent_tone = if prompt.protected_env {
            Tone::Danger
        } else {
            Tone::Warning
        };
        let header_color = if prompt.protected_env {
            ct.danger
        } else {
            ct.warning
        };

        let mut header_badges = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(Badge::new(line_badge, ct).tone(accent_tone));
        if prompt.protected_env {
            header_badges = header_badges.child(
                Badge::new(
                    i18n.msg_shared(WorkbenchKey::PanePasteGuardProtectedBadge),
                    ct,
                )
                .tone(Tone::Danger),
            );
        }

        let weak_edit = cx.weak_entity();
        let edit_btn = Button::new(
            ("paste-guard-edit", self.pane_id.as_u64()),
            i18n.msg_shared(if prompt.editing {
                WorkbenchKey::PanePasteGuardEditOn
            } else {
                WorkbenchKey::PanePasteGuardEditOff
            }),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Xs)
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_edit.update(cx, |this, cx| {
                if let Some(p) = &mut this.pending_paste {
                    p.editing = !p.editing;
                    cx.notify();
                }
            });
        });

        let weak_cancel = cx.weak_entity();
        let cancel_label = i18n.msg_shared(WorkbenchKey::PanePasteGuardCancel);
        let cancel_btn = Button::new(
            ("paste-guard-cancel", self.pane_id.as_u64()),
            cancel_label.clone(),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .a11y_label(cancel_label)
        .focus_ring(
            self.paste_focused_a11y_node
                == Some(crate::workbench::a11y::A11Y_NODE_PASTE_CONFIRM_CANCEL),
        )
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_cancel.update(cx, |this, cx| {
                let _ = this.cancel_pending_paste(cx);
            });
        });

        let weak_single = cx.weak_entity();
        let single_label = i18n.msg_shared(WorkbenchKey::PanePasteGuardPasteSingle);
        let single_btn = Button::new(
            ("paste-guard-single", self.pane_id.as_u64()),
            single_label.clone(),
            ct,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .a11y_label(single_label)
        .focus_ring(
            self.paste_focused_a11y_node
                == Some(crate::workbench::a11y::A11Y_NODE_PASTE_CONFIRM_SINGLE),
        )
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_single.update(cx, |this, cx| {
                let _ = this.confirm_pending_paste_single_line(cx);
            });
        });

        let weak_paste = cx.weak_entity();
        let paste_label = i18n.msg_shared(WorkbenchKey::PanePasteGuardPaste);
        let paste_btn = Button::new(
            ("paste-guard-confirm", self.pane_id.as_u64()),
            paste_label.clone(),
            ct,
        )
        .variant(if prompt.protected_env {
            ButtonVariant::Danger
        } else {
            ButtonVariant::Primary
        })
        .size(ControlSize::Sm)
        .a11y_label(paste_label)
        .focus_ring(
            self.paste_focused_a11y_node
                == Some(crate::workbench::a11y::A11Y_NODE_PASTE_CONFIRM_PASTE),
        )
        .motion(self.motion)
        .on_click(move |_window, cx| {
            let _ = weak_paste.update(cx, |this, cx| {
                let _ = this.confirm_pending_paste(cx);
            });
        });

        let preview_display = if prompt.editing {
            format!("{}▏", prompt.text)
        } else {
            prompt.text.clone()
        };

        let preview_box = div()
            .id(("paste-guard-preview", self.pane_id.as_u64()))
            .w_full()
            .min_w(ui_rem(0.0))
            .max_h(ui_rem(180.0))
            .overflow_y_scroll()
            .overflow_x_scroll()
            .p(px(9.0))
            .rounded(px(6.0))
            .bg(rgb_to_hsla(theme.palette.colors.term_bg, 0.96))
            .border_1()
            .border_color(if prompt.editing {
                theme.accent
            } else {
                theme.subtle_border
            })
            .text_size(ui_rem(11.5))
            .text_color(theme.text)
            .child(preview_display)
            .smooth_scroll();

        let single_preview = div()
            .w_full()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(5.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.divider_hairline)
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child(i18n.msg_shared(WorkbenchKey::PanePasteGuardSingleLineLabel)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(prompt.single_line_preview.clone()),
            );

        let card = div()
            .id(("paste-guard-modal", self.pane_id.as_u64()))
            .w_full()
            .max_w(ui_rem(540.0))
            .max_h_full()
            .overflow_y_scroll()
            .p(ui_rem(14.0))
            .rounded(ui_rem(10.0))
            .bg(theme.modal_bg)
            .border_1()
            .border_color(if prompt.protected_env {
                ct.danger
            } else {
                theme.overlay_border
            })
            .shadow(ct.modal_shadow(&self.motion))
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(ui_rem(7.0))
                            .child(render_icon(IconName::ShieldAlert, 15.0, header_color))
                            .child(
                                div()
                                    .text_size(ui_rem(13.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(i18n.msg_shared(WorkbenchKey::PanePasteGuardTitle)),
                            )
                            .child(header_badges),
                    )
                    .child(edit_btn),
            )
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text_muted)
                    .child(i18n.msg_shared(if prompt.protected_env {
                        WorkbenchKey::PanePasteGuardSubtitleProtected
                    } else {
                        WorkbenchKey::PanePasteGuardSubtitleNormal
                    })),
            )
            .child(preview_box)
            .child(single_preview)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(ui_rem(8.0))
                    .child(cancel_btn)
                    .child(single_btn)
                    .child(paste_btn),
            )
            .smooth_scroll()
            .motion(self.motion);

        let right_inset = self.minimap_right_inset_px();
        div()
            .id(("paste-guard-scrim", self.pane_id.as_u64()))
            .absolute()
            .inset_0()
            .pl(px(16.0))
            .pr(px(16.0 + right_inset))
            .py(px(16.0))
            .bg(theme.modal_scrim)
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .cursor_default()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    let _ = this.cancel_pending_paste(cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(card)
            .into_any_element()
    }

    pub(super) fn render_vi_status_overlay(&self, state: &ViModeState) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let pill_label = vi_mode_pill_label(state.selection_mode);
        let pill_tone = match state.selection_mode {
            ViSelectionMode::None => Tone::Accent,
            ViSelectionMode::Char | ViSelectionMode::Line | ViSelectionMode::Block => Tone::Warning,
        };

        let mut bar = div()
            .w_full()
            .px(px(10.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(ct.popover_bg)
            .border_1()
            .border_color(theme.accent)
            .shadow(ct.popover_shadow(&self.motion))
            .occlude()
            .cursor_default()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0));

        let mut left = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .min_w(px(0.0))
            .flex_1()
            .child(Badge::new(pill_label, ct).tone(pill_tone));

        if state.search_input_active {
            let prefix = state.search_direction.prefix_char();
            left = left.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .px(px(6.0))
                    .py(px(2.0))
                    .rounded(px(4.0))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.accent)
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(format!("{prefix}{}▏", state.search_query)),
            );
            if !state.search_query.is_empty() {
                let live_tone = if state.search_match_count > 0 {
                    Tone::Accent
                } else {
                    Tone::Danger
                };
                left = left
                    .child(Badge::new(format!("{}", state.search_match_count), ct).tone(live_tone));
            }
        } else {
            let pending_seq = match (state.count_prefix, state.pending_operator) {
                (Some(count), Some(op)) => Some(format!("{count}{op}")),
                (Some(count), None) => Some(format!("{count}")),
                (None, Some(op)) => Some(op.to_string()),
                (None, None) => None,
            };
            if let Some(seq) = pending_seq {
                left = left.child(Badge::new(seq, ct).tone(Tone::Neutral));
            }
            if let Some((found, match_count)) = self.vi_search_status
                && !state.search_query.is_empty()
            {
                let prefix_str = state.search_direction.prefix_char().to_string();
                let status_str = if found {
                    if let Some(idx) = state.search_match_index {
                        i18n.fmt_shared(WorkbenchKey::pane_vi_search_position(
                            prefix_str.as_str(),
                            state.search_query.as_str(),
                            idx.saturating_add(1),
                            match_count,
                        ))
                    } else {
                        i18n.fmt_shared(WorkbenchKey::pane_vi_search_matches(
                            state.search_query.as_str(),
                            match_count,
                        ))
                    }
                } else {
                    i18n.fmt_shared(WorkbenchKey::pane_vi_search_not_found_dir(
                        prefix_str.as_str(),
                        state.search_query.as_str(),
                    ))
                };
                left = left.child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(if found { theme.accent } else { ct.danger })
                        .whitespace_nowrap()
                        .truncate()
                        .child(status_str),
                );
            } else {
                left = left.child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(10.5))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.msg_shared(WorkbenchKey::PaneViHelp)),
                );
            }
        }

        let coords = format_vi_position_label(state);
        bar = bar.child(left).child(
            div()
                .flex_shrink_0()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .child(coords),
        );

        let right_inset = self.minimap_right_inset_px();
        div()
            .absolute()
            .left(px(8.0))
            .right(px(8.0 + right_inset))
            .bottom(px(8.0))
            .child(bar)
            .into_any_element()
    }

    pub(super) fn render_hints_overlay(
        &self,
        session: &HintSession,
        scroll_offset_y: f32,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let i18n = global_i18n().snapshot();
        let title = i18n.msg_shared(WorkbenchKey::PaneHintsBadge);
        let help = i18n.msg_shared(WorkbenchKey::PaneHintsHelp);
        let metrics = self.current_metrics();
        let padding = theme.surface_style.terminal_padding;
        let left_inset = self.content_left_inset_px();
        let typed = session.typed();
        let matching = session.matching_hints();
        let match_count = matching.len();

        let badge_bg = rgb_to_hsla(theme.palette.ansi.yellow, 0.96);
        let badge_fg = rgb_to_hsla(RgbColor::new(16, 18, 24), 1.0);
        let typed_fg = rgb_to_hsla(theme.palette.ansi.red, 1.0);
        let span_hl = rgb_to_hsla(theme.palette.colors.accent, 0.18);

        let mut layer = div().absolute().inset_0();

        for (idx, hint) in matching.into_iter().enumerate() {
            let hx = padding + left_inset + hint.start_col as f32 * metrics.cell_width;
            let hy = padding + scroll_offset_y + hint.row as f32 * metrics.line_height;
            let span_w = ((hint.end_col.saturating_sub(hint.start_col)).max(1) as f32
                * metrics.cell_width)
                .max(metrics.cell_width);

            // Subtle highlight behind matched token
            layer = layer.child(
                div()
                    .absolute()
                    .left(px(hx))
                    .top(px(hy))
                    .w(px(span_w))
                    .h(px(metrics.line_height))
                    .rounded(px(2.0))
                    .bg(span_hl),
            );

            // High-contrast 1–2 letter hint badge positioned at token start
            let remaining = hint.label.strip_prefix(typed).unwrap_or(&hint.label);
            let hint_owned = hint.clone();
            let badge = div()
                .id((
                    "pane-hint-badge",
                    (self.pane_id.as_u64() << 16) | idx as u64,
                ))
                .absolute()
                .left(px(hx))
                .top(px((hy - 1.0).max(0.0)))
                .px(px(4.0))
                .h(px(metrics.line_height.max(15.0)))
                .rounded(px(3.0))
                .bg(badge_bg)
                .border_1()
                .border_color(badge_fg.alpha(0.35))
                .flex()
                .items_center()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.activate_hint_match(&hint_owned, ev.modifiers.shift, cx);
                    }),
                )
                .when(!typed.is_empty(), |d| {
                    d.child(div().text_color(typed_fg).child(typed.to_ascii_uppercase()))
                })
                .child(
                    div()
                        .text_color(badge_fg)
                        .child(remaining.to_ascii_uppercase()),
                );

            layer = layer.child(badge);
        }

        // Bottom hints mode status pill
        let prefix_display = if typed.is_empty() {
            format!("{match_count}")
        } else {
            format!("\"{}\" ({match_count})", typed.to_ascii_uppercase())
        };
        let right_inset = self.minimap_right_inset_px();
        layer = layer.child(
            div()
                .absolute()
                .left(px(8.0))
                .right(px(8.0 + right_inset))
                .bottom(px(8.0))
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(ct.popover_bg)
                .border_1()
                .border_color(theme.accent)
                .shadow(ct.popover_shadow(&self.motion))
                .occlude()
                .cursor_default()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w(px(0.0))
                        .flex_1()
                        .child(Badge::new(title, ct).tone(Tone::Warning))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(ui_rem(10.5))
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(help),
                        ),
                )
                .child(Badge::new(prefix_display, ct).tone(Tone::Neutral)),
        );

        layer.into_any_element()
    }

    pub(super) fn render_feedback_banner(&self, message: SharedString) -> gpui_kit::AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let right_inset = self.minimap_right_inset_px();
        let right_pad = theme.ui_scale().to_px_f32(12.0) + right_inset;
        div()
            .absolute()
            .top(ui_rem(10.0))
            .left(ui_rem(12.0))
            .right(px(right_pad))
            .flex()
            .justify_end()
            .child(
                div()
                    .max_w(ui_rem(360.0))
                    .px(ui_rem(10.0))
                    .py(ui_rem(5.0))
                    .rounded(ui_rem(6.0))
                    .bg(ct.popover_bg)
                    .border_1()
                    .border_color(theme.accent)
                    .shadow(ct.popover_shadow(&self.motion))
                    .occlude()
                    .cursor_default()
                    .text_size(ui_rem(11.0))
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(message),
            )
            .into_any_element()
    }
}
