//! Workbench controller for Pawsh's command history service (`P2.4`):
//! - OSC 133 completed-command recording into `HistoryService` (non-blocking background `redb`)
//! - Ctrl+R fuzzy history search modal lifecycle, keyboard dispatch, and action execution
//!   (`Enter` insert without executing, `Alt+Enter` routed through env-isolation command guard,
//!   `Delete` single entry)
//! - Clear Command History bilingual confirmation modal (shared by Preferences & Command Palette)
//! - Live settings sync (`history.enabled`, `ghost_text_enabled`, `ctrl_r_mode`, `max_entries`,
//!   `ignore_space_prefix`, `exclude_patterns`)

use super::PawshWorkbench;
use super::a11y::{
    self, A11Y_NODE_CLEAR_HISTORY_CONFIRM, A11Y_NODE_CLEAR_HISTORY_DIALOG, A11Y_NODE_HISTORY_CLOSE,
    A11Y_NODE_HISTORY_DELETE, A11Y_NODE_HISTORY_DIALOG, A11Y_NODE_HISTORY_INPUT,
    A11Y_NODE_HISTORY_LIST, A11Y_NODE_HISTORY_RUN, FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM,
    FOCUS_SCOPE_HISTORY_SEARCH, HistorySearchA11yLabels,
};
use super::history_overlay::{
    ClearHistoryConfirmAction, ClearHistoryConfirmCallback, HistoryOverlayAction,
    HistoryOverlayCallback, HistorySearchOverlayState, evaluate_history_alt_enter_guard,
};
use super::input::should_delegate_key_down_to_input_handler_with_option_compose;
use super::workspace_persistence::unix_epoch_ms;
use crate::i18n::WorkbenchKey;
use gpui_kit::{Context, KeyDownEvent, Window};
use pawsh_components::TextEditOutcome;
use pawsh_config::CtrlRMode;
use pawsh_core::{
    HistoryStoreError, KeyCode, Modifiers, NewHistoryEntry, NoticeLevel, PaneId, SessionId,
    SessionNotice, SessionTarget, TerminalInputEvent, TerminalKeyEvent,
};
use pawsh_plugin_api::{
    CommandExecutionContext, CommandInterceptDecision, HookFlags, TerminalInputKind,
};
use pawsh_ui::ModifierCancelReason;
use pawsh_ui::a11y::FocusKeyEvent;
use std::path::Path;
use std::rc::Rc;

/// Control sequence that moves to the end of the current prompt line (`Ctrl+E`, `0x05`) and
/// discards the full line buffer (`Ctrl+U`, `0x15`) across bash, zsh, fish, and Emacs-mode
/// PSReadLine so inserting/running a Ctrl+R command never concatenates onto stale partial input.
pub(crate) const PROMPT_CLEAR_LINE_BYTES: &[u8] = &[0x05, 0x15];

/// Returns `true` when the active terminal prompt already contains unexecuted input according to
/// either the live OSC 133/line prompt snapshot or the local keystroke tracker.
#[must_use]
pub(crate) fn prompt_has_existing_input(
    prompt_input: Option<&str>,
    tracked_line: Option<&str>,
) -> bool {
    prompt_input.is_some_and(|s| !s.is_empty()) || tracked_line.is_some_and(|s| !s.is_empty())
}

/// Prepares a historical command string for **Insert without executing** (`Enter` in Ctrl+R).
///
/// - Always strips trailing `\r`/`\n` so insertion never executes.
/// - When `bracketed_paste` (`DECSET 2004`) is enabled, preserves internal newlines so the shell
///   places the full multiline command into its editing buffer via `\x1b[200~...\x1b[201~`.
/// - When `bracketed_paste` is disabled, collapses internal `\r`/`\n` breaks into single spaces
///   so non-bracketed shells never execute intermediate lines prematurely.
#[must_use]
pub(crate) fn sanitize_command_for_insert(command: &str, bracketed_paste: bool) -> String {
    let trimmed = command.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return String::new();
    }
    if bracketed_paste {
        trimmed.to_string()
    } else {
        let mut out = String::with_capacity(trimmed.len());
        let mut pending_space = false;
        for ch in trimmed.chars() {
            if ch == '\r' || ch == '\n' {
                pending_space = !out.is_empty();
            } else {
                if pending_space {
                    if !out.ends_with(char::is_whitespace) && !ch.is_whitespace() {
                        out.push(' ');
                    }
                    pending_space = false;
                }
                out.push(ch);
            }
        }
        out
    }
}

/// Builds the ordered PTY input events for Ctrl+R **Insert** (`Enter`):
/// optionally clears stale prompt input first, then inserts via `TerminalInputEvent::Paste`.
#[must_use]
pub(crate) fn build_history_insert_events(
    command: &str,
    has_existing_prompt_input: bool,
    bracketed_paste: bool,
) -> Vec<TerminalInputEvent> {
    let payload = sanitize_command_for_insert(command, bracketed_paste);
    if payload.is_empty() {
        return Vec::new();
    }
    let mut events = Vec::with_capacity(2);
    if has_existing_prompt_input {
        events.push(TerminalInputEvent::RawBytes(
            PROMPT_CLEAR_LINE_BYTES.to_vec(),
        ));
    }
    events.push(TerminalInputEvent::Paste(payload));
    events
}

/// Builds the complete raw PTY execution bytes for guarded Ctrl+R **Run** (`Alt+Enter`):
/// optionally clears stale prompt input first, encodes the command (wrapping multiline text in
/// bracketed paste markers when `?2004h` is active, or collapsing line breaks otherwise), and
/// terminates with a single `\r`.
#[must_use]
pub(crate) fn build_history_run_bytes(
    command: &str,
    has_existing_prompt_input: bool,
    bracketed_paste: bool,
) -> Vec<u8> {
    let payload = sanitize_command_for_insert(command, bracketed_paste);
    if payload.is_empty() {
        return Vec::new();
    }
    let mut bytes = Vec::with_capacity(payload.len().saturating_add(16));
    if has_existing_prompt_input {
        bytes.extend_from_slice(PROMPT_CLEAR_LINE_BYTES);
    }
    if bracketed_paste && payload.contains('\n') {
        let safe = payload.replace("\x1b[201~", "");
        bytes.extend_from_slice(b"\x1b[200~");
        bytes.extend_from_slice(safe.as_bytes());
        bytes.extend_from_slice(b"\x1b[201~");
    } else {
        bytes.extend_from_slice(payload.as_bytes());
    }
    bytes.push(b'\r');
    bytes
}

/// Extracts a clean host/session target identifier stored in `HistoryRecord::host`.
#[must_use]
pub fn history_host_for_target(target: &SessionTarget) -> String {
    if target.is_local() {
        return "local".to_string();
    }
    let label = target.display_label();
    let trimmed = label.trim();
    if trimmed.is_empty() {
        target.transport_id.clone()
    } else {
        trimmed.to_string()
    }
}

/// Extracts a normalized shell name (e.g. `"zsh"`, `"bash"`, `"fish"`, `"pwsh"`) for
/// `HistoryRecord::shell` from session metadata and live worker shell path.
#[must_use]
pub fn detect_session_shell_name(target: &SessionTarget, resolved_program: Option<&str>) -> String {
    let raw = resolved_program
        .map(str::to_string)
        .or_else(|| target.as_local_config().and_then(|c| c.program));
    if let Some(prog) = raw {
        let stem = Path::new(&prog)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&prog)
            .trim()
            .to_ascii_lowercase();
        if !stem.is_empty() {
            return match stem.as_str() {
                "powershell" | "pwsh" => "pwsh".to_string(),
                other => other.to_string(),
            };
        }
    }
    if target.is_local() {
        "shell".to_string()
    } else {
        target.transport_id.clone()
    }
}

impl PawshWorkbench {
    pub(super) fn make_history_overlay_callback(cx: &Context<Self>) -> HistoryOverlayCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_history_overlay_action(action, window, cx);
                });
            });
        })
    }

    pub(super) fn make_clear_history_confirm_callback(
        cx: &Context<Self>,
    ) -> ClearHistoryConfirmCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, cx| {
            let weak = weak.clone();
            window.defer(cx, move |window, cx| {
                let _ = weak.update(cx, |wb, cx| {
                    wb.handle_clear_history_confirm_action(action, window, cx);
                });
            });
        })
    }

    /// Synchronizes `[history]` settings into the shared background [`pawsh_core::HistoryService`],
    /// Preferences UI snapshot, and every live [`crate::terminal_pane::TerminalPaneView`].
    pub(super) fn sync_history_settings_to_service_and_panes(&mut self, cx: &mut Context<Self>) {
        let cfg = self.state.config.history.clamped();
        self.services
            .history_service
            .update_settings_async(cfg.to_privacy_policy(), cfg.max_entries);
        self.state.terminal_ui.history_settings_snapshot = cfg.clone();
        self.state.terminal_ui.history_entry_count = self.services.history_service.cached_len();

        let ghost_enabled = cfg.ghost_text_enabled;
        for pane in self.sessions.pane_views.values() {
            pane.update(cx, |p, cx| {
                p.set_ghost_text_enabled(ghost_enabled, cx);
            });
        }
    }

    /// Returns `true` when `session_id` should use echo-verified prompt-line history capture
    /// (remote SSH / non-OSC-133 sessions, or interactive nested subshells like `sudo -i` /
    /// `docker exec` running inside a remote OSC 133 session).
    pub(super) fn should_capture_non_osc133_prompt_history(&self, session_id: SessionId) -> bool {
        if !self.state.config.history.enabled {
            return false;
        }
        let Some(meta) = self.state.sessions.get(&session_id) else {
            return false;
        };
        let worker = self.sessions.manager.get(session_id);
        let has_osc133 =
            meta.has_osc133 || worker.is_some_and(pawsh_term::SessionWorkerHandle::has_osc133);
        if !has_osc133 {
            if !meta.target.is_local() {
                return true;
            }
            // Local non-OSC-133 shell: avoid mislabeling interactive `ssh`/`mosh`/`docker exec`
            // sub-commands as `"local"` while that remote tool owns the terminal.
            let in_nested_remote = meta.last_submitted_remote_command.is_some()
                || meta
                    .running_command
                    .as_deref()
                    .is_some_and(pawsh_term::is_interactive_remote_command);
            return !in_nested_remote;
        }
        // Native remote session with OSC 133: also capture commands run inside a nested
        // interactive subshell (`sudo -i`, `docker exec -it ... bash`, `su`, `bash`) where the
        // outer OSC 133 block stays Running and inner prompts omit OSC 133 markers.
        !meta.target.is_local()
            && worker
                .and_then(pawsh_term::SessionWorkerHandle::running_command)
                .as_deref()
                .is_some_and(pawsh_term::is_interactive_subshell_command)
    }

    fn resolve_history_session_fields(
        &self,
        session_id: SessionId,
        cwd: Option<String>,
        prefer_osc_cwd: bool,
    ) -> (String, String, String) {
        match self.state.sessions.get(&session_id) {
            Some(meta) => {
                let worker = self.sessions.manager.get(session_id);
                let resolved_prog =
                    worker.and_then(pawsh_term::SessionWorkerHandle::resolved_shell_program);
                let osc_cwd = worker
                    .and_then(|w| w.latest_snapshot().cwd.as_ref().map(ToString::to_string))
                    .filter(|s| !s.trim().is_empty());
                let host = history_host_for_target(&meta.target);
                let shell = detect_session_shell_name(&meta.target, resolved_prog.as_deref());
                let supplied_cwd = cwd.filter(|s| !s.trim().is_empty());
                let eff_cwd = if prefer_osc_cwd {
                    osc_cwd
                        .or(supplied_cwd)
                        .or_else(|| meta.cwd.clone())
                        .unwrap_or_default()
                } else {
                    supplied_cwd
                        .or(osc_cwd)
                        .or_else(|| meta.cwd.clone())
                        .unwrap_or_default()
                };
                (host, shell, eff_cwd)
            }
            None => (
                "local".to_string(),
                "shell".to_string(),
                cwd.unwrap_or_default(),
            ),
        }
    }

    /// Records a completed OSC 133 command asynchronously into Pawsh's `redb` history store
    /// (zero blocking I/O on the GPUI thread; mandatory P1.5 redaction & privacy rules applied).
    pub(super) fn record_osc133_completed_command(
        &mut self,
        session_id: SessionId,
        command: String,
        osc133_started_with_space: bool,
        exit_code: Option<i32>,
        duration_ms: Option<u64>,
        cwd: Option<String>,
    ) {
        if !self.state.config.history.enabled {
            return;
        }
        let (raw_submitted, prev_prompt_rec) = match self.state.sessions.get_mut(&session_id) {
            Some(meta) => (
                meta.last_submitted_raw_command.take(),
                meta.last_prompt_recorded.take(),
            ),
            None => (None, None),
        };
        let started_with_space = osc133_started_with_space
            || command.starts_with(' ')
            || raw_submitted
                .as_deref()
                .is_some_and(|raw| raw.starts_with(' '));

        let raw_command = if !command.trim().is_empty() {
            command
        } else if let Some(raw) = raw_submitted {
            raw
        } else {
            return;
        };

        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        // If a non-OSC-133 -> OSC-133 transition just recorded the exact same command moments
        // earlier, skip inserting a duplicate record.
        if let Some((prev_cmd, prev_ts)) = prev_prompt_rec
            && prev_cmd == raw_command.trim()
            && now_ms.saturating_sub(prev_ts).abs() <= 30_000
        {
            return;
        }

        let (host, shell, effective_cwd) =
            self.resolve_history_session_fields(session_id, cwd, false);
        let mut entry = NewHistoryEntry::new(
            raw_command,
            effective_cwd,
            host,
            shell,
            exit_code,
            duration_ms,
            now_ms,
        );
        entry.started_with_space = started_with_space;
        let _ = self.services.history_service.record_async(entry);
        self.state.terminal_ui.history_entry_count = self.services.history_service.cached_len();
    }

    /// Records an echo-verified command captured from a non-OSC-133 interactive shell prompt
    /// (or nested remote subshell) into `HistoryService` with privacy & P1.5 redaction enforced.
    pub(super) fn record_prompt_submitted_command(
        &mut self,
        session_id: SessionId,
        command: &str,
        prompt_started_with_space: bool,
        cwd: Option<String>,
    ) -> bool {
        if !self.should_capture_non_osc133_prompt_history(session_id) {
            return false;
        }
        let in_nested_osc133_subshell = self
            .state
            .sessions
            .get(&session_id)
            .is_some_and(|meta| meta.has_osc133)
            || self
                .sessions
                .manager
                .get(session_id)
                .is_some_and(pawsh_term::SessionWorkerHandle::has_osc133);
        let raw_submitted = self
            .state
            .sessions
            .get_mut(&session_id)
            .and_then(|meta| meta.last_submitted_raw_command.take());
        let started_with_space = prompt_started_with_space
            || command.starts_with(' ')
            || raw_submitted
                .as_deref()
                .is_some_and(|raw| raw.starts_with(' '));

        let trimmed = command.trim();
        if trimmed.is_empty() {
            return false;
        }

        let (host, shell, effective_cwd) =
            self.resolve_history_session_fields(session_id, cwd, !in_nested_osc133_subshell);
        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        let mut entry = NewHistoryEntry::new(
            command.to_string(),
            effective_cwd,
            host,
            shell,
            None,
            None,
            now_ms,
        );
        entry.started_with_space = started_with_space;
        let recorded = self.services.history_service.record_async(entry);
        if recorded {
            self.state.terminal_ui.history_entry_count = self.services.history_service.cached_len();
            if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                meta.last_prompt_recorded = Some((trimmed.to_string(), now_ms));
            }
        }
        recorded
    }

    /// Records a command executed programmatically via Pawsh UI (History Panel Run, Ctrl+R
    /// `Alt+Enter`, Command Guard Execute, or Runbook/Snippet `ExecuteGuardedCommand`) on a
    /// non-OSC-133 session so remote history updates immediately without waiting for OSC 133.
    pub(crate) fn record_programmatic_non_osc133_command(
        &mut self,
        session_id: SessionId,
        command: &str,
        pane_cwd_hint: Option<String>,
    ) -> bool {
        if !self.should_capture_non_osc133_prompt_history(session_id) {
            return false;
        }
        let started_with_space = command.starts_with(' ');
        self.record_prompt_submitted_command(session_id, command, started_with_space, pane_cwd_hint)
    }

    /// Toggles `history.ctrl_r_mode` between `Intercept` and `Off` (invoked from Command Palette).
    pub(super) fn toggle_ctrl_r_mode_command(&mut self, cx: &mut Context<Self>) {
        let next = match self.state.config.history.ctrl_r_mode {
            CtrlRMode::Intercept => CtrlRMode::Off,
            CtrlRMode::Off => CtrlRMode::Intercept,
        };
        self.state.config.history.ctrl_r_mode = next;
        self.sync_history_settings_to_service_and_panes(cx);
        self.schedule_debounced_save(cx);

        let i18n = self.i18n_snapshot();
        let msg = match next {
            CtrlRMode::Intercept => i18n.msg(WorkbenchKey::HistoryCtrlRModeInterceptToast),
            CtrlRMode::Off => i18n.msg(WorkbenchKey::HistoryCtrlRModeOffToast),
        };
        if let Some((_, sid)) = self.state.active_pane_and_session() {
            self.show_session_notice(sid, SessionNotice::info(msg, 2_800), cx);
        }
        cx.notify();
    }

    /// Opens the Ctrl+R Pawsh Command History fuzzy search modal bound to the active pane.
    pub fn open_history_search_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        // Dismiss any non-blocking popovers/plugin overlays cleanly before opening Ctrl+R.
        self.set_active_popover(None, cx);
        self.set_active_overlay(None, cx);

        let active = self.state.active_pane_and_session();
        let (session_id, pane_id, cwd, host, initial_query) = if let Some((pid, sid)) = active {
            let pane_cwd = self
                .sessions
                .pane_views
                .get(&pid)
                .and_then(|p| p.read(cx).snapshot().cwd.as_deref().map(ToOwned::to_owned));
            let meta_cwd = self.state.sessions.get(&sid).and_then(|m| m.cwd.clone());
            let cwd = pane_cwd.or(meta_cwd);
            let host = self
                .state
                .sessions
                .get(&sid)
                .map(|m| history_host_for_target(&m.target));
            let prompt_seed = self
                .sessions
                .pane_views
                .get(&pid)
                .and_then(|p| p.read(cx).active_prompt_snapshot())
                .map(|snap| snap.input.trim().to_string())
                .filter(|s| !s.is_empty());
            (Some(sid), Some(pid), cwd, host, prompt_seed)
        } else {
            (None, None, None, None, None)
        };

        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        let mut overlay =
            HistorySearchOverlayState::open_for_pane(session_id, pane_id, cwd, host, initial_query);
        overlay.refresh_results(&self.services.history_service, now_ms);
        self.overlays.history_overlay = Some(overlay);

        let i18n = self.i18n_snapshot();
        let title = i18n.msg(WorkbenchKey::HistoryOverlayTitle);
        let search_label = i18n.msg(WorkbenchKey::HistoryOverlayPlaceholder);
        let insert_label = i18n.msg(WorkbenchKey::HistoryActionInsert);
        let run_label = i18n.msg(WorkbenchKey::HistoryActionRun);
        let delete_label = i18n.msg(WorkbenchKey::HistoryActionDelete);
        let close_label = i18n.msg(WorkbenchKey::HistoryActionClose);
        let a11y_labels = HistorySearchA11yLabels {
            title: &title,
            search_label: &search_label,
            insert_label: &insert_label,
            run_label: &run_label,
            delete_label: &delete_label,
            close_label: &close_label,
        };
        a11y::push_history_search_modal_scope(&mut self.overlays.a11y, &a11y_labels, i18n.locale());

        if self.services.ui_extensions.has_modifier_observers() {
            let actions = self
                .services
                .ui_extensions
                .dispatch_modifier_gesture_cancel(ModifierCancelReason::WindowBlur, window, cx);
            if !actions.is_empty() {
                self.dispatch_host_actions(actions, window, cx);
            }
        }
        let now = cx.background_executor().now();
        self.overlays
            .history_overlay_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays.history_overlay_motion.set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    /// Closes the Ctrl+R Command History modal and restores focus cleanly.
    pub fn close_history_search_overlay(&mut self, cx: &mut Context<Self>) {
        if self.overlays.history_overlay.take().is_none() {
            return;
        }
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            FOCUS_SCOPE_HISTORY_SEARCH,
            A11Y_NODE_HISTORY_DIALOG,
        );
        let now = cx.background_executor().now();
        self.overlays.history_overlay_motion.set_open_at(false, now);
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    pub(super) fn handle_history_overlay_action(
        &mut self,
        action: HistoryOverlayAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        match action {
            HistoryOverlayAction::Close => {
                self.close_history_search_overlay(cx);
            }
            HistoryOverlayAction::SetQuerySelection { anchor, cursor } => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                    overlay.query.set_selection(anchor, cursor);
                    let _ = self
                        .overlays
                        .a11y
                        .focus_manager_mut()
                        .set_focus(A11Y_NODE_HISTORY_INPUT);
                    cx.notify();
                }
            }
            HistoryOverlayAction::ClearQuery => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                    overlay.query.clear();
                    overlay.refresh_results(&self.services.history_service, now_ms);
                    cx.notify();
                }
            }
            HistoryOverlayAction::ToggleThisDir => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut()
                    && overlay.active_cwd.is_some()
                {
                    overlay.filter_cwd_only = !overlay.filter_cwd_only;
                    overlay.refresh_results(&self.services.history_service, now_ms);
                    cx.notify();
                }
            }
            HistoryOverlayAction::ToggleThisHost => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut()
                    && overlay.active_host.is_some()
                {
                    overlay.filter_host_only = !overlay.filter_host_only;
                    overlay.refresh_results(&self.services.history_service, now_ms);
                    cx.notify();
                }
            }
            HistoryOverlayAction::ToggleFailedOnly => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                    overlay.filter_failed_only = !overlay.filter_failed_only;
                    overlay.refresh_results(&self.services.history_service, now_ms);
                    cx.notify();
                }
            }
            HistoryOverlayAction::SetDateFilter(date) => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                    overlay.filter_date = date;
                    overlay.refresh_results(&self.services.history_service, now_ms);
                    cx.notify();
                }
            }
            HistoryOverlayAction::SelectIndex(idx) => {
                if let Some(overlay) = self.overlays.history_overlay.as_mut()
                    && idx < overlay.results.len()
                {
                    overlay.selected = idx;
                    cx.notify();
                }
            }
            HistoryOverlayAction::DeleteSelected => {
                let id = self
                    .overlays
                    .history_overlay
                    .as_ref()
                    .and_then(HistorySearchOverlayState::selected_record)
                    .map(|r| r.id);
                if let Some(id) = id {
                    self.delete_history_entry_from_overlay(id, cx);
                }
            }
            HistoryOverlayAction::DeleteById(id) => {
                self.delete_history_entry_from_overlay(id, cx);
            }
            HistoryOverlayAction::InsertSelected => {
                let selected = self.overlays.history_overlay.as_ref().and_then(|o| {
                    o.selected_record()
                        .map(|r| (r.command.clone(), o.active_pane_id, o.active_session_id))
                });
                self.close_history_search_overlay(cx);
                if let Some((cmd, pane_opt, sess_opt)) = selected {
                    self.insert_history_command_into_prompt(&cmd, pane_opt, sess_opt, window, cx);
                }
            }
            HistoryOverlayAction::RunSelected => {
                let selected = self.overlays.history_overlay.as_ref().and_then(|o| {
                    o.selected_record()
                        .map(|r| (r.command.clone(), o.active_pane_id, o.active_session_id))
                });
                self.close_history_search_overlay(cx);
                if let Some((cmd, pane_opt, sess_opt)) = selected {
                    self.execute_history_command_with_guard(&cmd, pane_opt, sess_opt, window, cx);
                }
            }
        }
    }

    fn delete_history_entry_from_overlay(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.services.history_service.is_in_memory() {
            let res = self.services.history_service.delete_entry_in_memory(id);
            self.apply_delete_history_result(id, res, cx);
            return;
        }
        let svc = std::sync::Arc::clone(&self.services.history_service);
        let rt_handle = self.sessions.manager.runtime().handle().clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        rt_handle.spawn(async move {
            let res = svc.delete_entry(id).await;
            let _ = tx.send(res);
        });
        cx.spawn(async move |this, cx| {
            let res = rx.await.unwrap_or(Err(HistoryStoreError::WorkerClosed));
            let _ = this.update(cx, |wb, cx| {
                wb.apply_delete_history_result(id, res, cx);
            });
        })
        .detach();
    }

    pub(super) fn apply_delete_history_result(
        &mut self,
        id: u64,
        result: Result<bool, HistoryStoreError>,
        cx: &mut Context<Self>,
    ) {
        self.state.terminal_ui.history_entry_count = self.services.history_service.cached_len();
        if let Some(overlay) = self.overlays.history_overlay.as_mut() {
            let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
            overlay.refresh_results(&self.services.history_service, now_ms);
        }
        if let Err(err) = result {
            tracing::warn!(id, error = %err, "failed to delete command history entry");
            let i18n = self.i18n_snapshot();
            let err_str = err.to_string();
            let msg = i18n.fmt(WorkbenchKey::history_delete_failed_toast(err_str.as_str()));
            if let Some((_, sid)) = self.state.active_pane_and_session() {
                self.show_session_notice(
                    sid,
                    SessionNotice {
                        level: NoticeLevel::Error,
                        message: msg,
                        transient_ms: 4_000,
                    },
                    cx,
                );
            }
        }
        cx.notify();
    }

    fn active_prompt_has_input(
        &self,
        pane_id: PaneId,
        session_id: SessionId,
        cx: &Context<Self>,
    ) -> bool {
        let snap_input = self
            .sessions
            .pane_views
            .get(&pane_id)
            .and_then(|p| p.read(cx).active_prompt_snapshot())
            .map(|s| s.input);
        let tracked = self
            .sessions
            .command_line_tracker
            .raw_current_line(session_id);
        prompt_has_existing_input(snap_input.as_deref(), tracked)
    }

    /// Inserts `command` into the target pane's active prompt WITHOUT executing (`Enter` in Ctrl+R
    /// or History Side Panel).
    ///
    /// Clears stale partial prompt input before pasting, and sends via `TerminalInputEvent::Paste`
    /// (collapsing internal `\r`/`\n` when bracketed paste `?2004h` is not active so multiline
    /// history commands never prematurely execute).
    pub(super) fn insert_history_command_into_prompt(
        &mut self,
        command: &str,
        pane_opt: Option<PaneId>,
        session_opt: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = pane_opt
            .zip(session_opt)
            .or_else(|| {
                session_opt.and_then(|sid| {
                    self.tab_and_pane_for_session(sid)
                        .map(|(_, pid)| (pid, sid))
                })
            })
            .or_else(|| self.state.active_pane_and_session());
        let Some((pane_id, session_id)) = target else {
            return;
        };
        let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() else {
            return;
        };
        let has_existing = self.active_prompt_has_input(pane_id, session_id, cx);
        let bracketed = pane.read(cx).bracketed_paste_enabled();
        let events = build_history_insert_events(command, has_existing, bracketed);
        if events.is_empty() {
            return;
        }
        let sanitized = sanitize_command_for_insert(command, bracketed);
        pane.update(cx, |p, cx| {
            for ev in &events {
                p.send_input_bypassing_paste_guard(ev, cx);
            }
        });
        if has_existing {
            self.sessions.command_line_tracker.clear(session_id);
        }
        self.sessions
            .command_line_tracker
            .push_text(session_id, &sanitized);
        self.notify_intellisense_input(session_id, pane_id, TerminalInputKind::Text, window, cx);
    }

    /// Executes `command` immediately (`Alt+Enter` in Ctrl+R or History Side Panel), clearing any
    /// partial prompt input first and routing strictly through active env-isolation /
    /// command-intercept plugins so PROD/STAGING confirmations and blocks are NEVER bypassed!
    pub(super) fn execute_history_command_with_guard(
        &mut self,
        command: &str,
        pane_opt: Option<PaneId>,
        session_opt: Option<SessionId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean = command.trim_end_matches(['\r', '\n']).to_string();
        if clean.is_empty() {
            return;
        }
        let target = pane_opt
            .zip(session_opt)
            .or_else(|| {
                session_opt.and_then(|sid| {
                    self.tab_and_pane_for_session(sid)
                        .map(|(_, pid)| (pid, sid))
                })
            })
            .or_else(|| self.state.active_pane_and_session());
        let Some((pane_id, session_id)) = target else {
            return;
        };
        let has_existing = self.active_prompt_has_input(pane_id, session_id, cx);
        let bracketed = self
            .sessions
            .pane_views
            .get(&pane_id)
            .is_some_and(|p| p.read(cx).bracketed_paste_enabled());

        let enter_ev = TerminalInputEvent::KeyEvent(TerminalKeyEvent::press(
            KeyCode::Enter,
            Modifiers::empty(),
        ));

        if let Some(meta) = self.state.sessions.get(&session_id).cloned()
            && self
                .services
                .plugin_host
                .hook_mask()
                .is_active(HookFlags::ON_COMMAND_INTERCEPT)
        {
            let env_style = self.resolve_env_style_for_session(session_id, &meta.target);
            let env_tag = env_style
                .as_ref()
                .map(|s| s.id.clone())
                .or_else(|| meta.target.env_tag.clone());
            let guard_ctx = CommandExecutionContext {
                session_id,
                pane_id: Some(pane_id),
                command: clean.clone(),
                cwd: meta.cwd.clone(),
                transport_id: meta.target.transport_id.clone(),
                session_label: meta.title.clone(),
                env_tag,
                from_paste: false,
            };
            let decision = evaluate_history_alt_enter_guard(&self.services.plugin_host, &guard_ctx);
            if !matches!(decision, CommandInterceptDecision::Allow) {
                let rerun_bytes = build_history_run_bytes(&clean, has_existing, bracketed);
                self.open_command_guard_modal_req(
                    super::command_guard::CommandGuardModalRequest {
                        session_id,
                        pane_id,
                        command: clean,
                        env_style: env_style.as_ref(),
                        fallback_env_tag: meta.target.env_tag,
                        decision,
                        pending_enter_event: TerminalInputEvent::RawBytes(rerun_bytes),
                        command_already_on_prompt: false,
                    },
                    window,
                    cx,
                );
                return;
            }
        }

        if let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() {
            let pane_cwd_hint = pane
                .read(cx)
                .active_prompt_snapshot()
                .and_then(|s| s.cwd_hint.map(|c| c.to_string()));
            if let Some(meta) = self.state.sessions.get_mut(&session_id) {
                meta.last_submitted_raw_command = Some(clean.clone());
            }
            let events = build_history_insert_events(&clean, has_existing, bracketed);
            pane.update(cx, |p, cx| {
                for ev in &events {
                    p.send_input_bypassing_paste_guard(ev, cx);
                }
                p.send_input_bypassing_paste_guard(&enter_ev, cx);
            });
            self.sessions.command_line_tracker.clear(session_id);
            if self.record_programmatic_non_osc133_command(session_id, &clean, pane_cwd_hint) {
                cx.notify();
            }
            self.notify_intellisense_input(
                session_id,
                pane_id,
                TerminalInputKind::Submit,
                window,
                cx,
            );
        }
    }

    /// Keyboard handler for the blocking Ctrl+R fuzzy search overlay.
    pub(super) fn handle_history_overlay_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let mods = &ks.modifiers;
        let no_cmd_mods = !mods.control && !mods.alt && !mods.platform;

        if ks.key == "escape" && no_cmd_mods {
            self.close_history_search_overlay(cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self
                .overlays
                .a11y
                .handle_focus_key(FocusKeyEvent::Tab { shift: mods.shift });
            cx.notify();
            cx.stop_propagation();
            return;
        }

        // Alt+Enter executes immediately (routed through env-isolation guard!)
        if ks.key == "enter" && mods.alt && !mods.control && !mods.platform {
            self.handle_history_overlay_action(HistoryOverlayAction::RunSelected, window, cx);
            cx.stop_propagation();
            return;
        }

        // Enter respects focused button or inserts selected command
        if ks.key == "enter" && no_cmd_mods {
            match self.overlays.a11y.focus_manager().focused() {
                Some(A11Y_NODE_HISTORY_CLOSE) => {
                    self.handle_history_overlay_action(HistoryOverlayAction::Close, window, cx);
                }
                Some(A11Y_NODE_HISTORY_DELETE) => {
                    self.handle_history_overlay_action(
                        HistoryOverlayAction::DeleteSelected,
                        window,
                        cx,
                    );
                }
                Some(A11Y_NODE_HISTORY_RUN) => {
                    self.handle_history_overlay_action(
                        HistoryOverlayAction::RunSelected,
                        window,
                        cx,
                    );
                }
                _ => {
                    self.handle_history_overlay_action(
                        HistoryOverlayAction::InsertSelected,
                        window,
                        cx,
                    );
                }
            }
            cx.stop_propagation();
            return;
        }

        // List navigation: Up/Down, Ctrl+P/Ctrl+N, PageUp/PageDown
        if (ks.key == "up" && no_cmd_mods)
            || (ks.key.eq_ignore_ascii_case("p") && mods.control && !mods.alt && !mods.platform)
        {
            if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                overlay.move_selection(-1);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if (ks.key == "down" && no_cmd_mods)
            || (ks.key.eq_ignore_ascii_case("n") && mods.control && !mods.alt && !mods.platform)
        {
            if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                overlay.move_selection(1);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "pageup" && no_cmd_mods {
            if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                overlay.move_selection(-8);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }
        if ks.key == "pagedown" && no_cmd_mods {
            if let Some(overlay) = self.overlays.history_overlay.as_mut() {
                overlay.move_selection(8);
                cx.notify();
            }
            cx.stop_propagation();
            return;
        }

        // Delete selected entry (`Shift+Delete`, or `Delete` when list/button focused, or `Delete` when query empty)
        let focused = self.overlays.a11y.focus_manager().focused();
        let query_empty = self
            .overlays
            .history_overlay
            .as_ref()
            .is_some_and(|o| o.query.is_empty());
        if ks.key == "delete"
            && !mods.control
            && !mods.alt
            && !mods.platform
            && (mods.shift
                || focused == Some(A11Y_NODE_HISTORY_LIST)
                || focused == Some(A11Y_NODE_HISTORY_DELETE)
                || query_empty)
        {
            self.handle_history_overlay_action(HistoryOverlayAction::DeleteSelected, window, cx);
            cx.stop_propagation();
            return;
        }

        // Route printable typing & editing into the fuzzy query input
        if should_delegate_key_down_to_input_handler_with_option_compose(
            event,
            cfg!(target_os = "macos"),
        ) {
            return;
        }

        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        if let Some(overlay) = self.overlays.history_overlay.as_mut() {
            match overlay.query.handle_keystroke(ks, cx, false) {
                TextEditOutcome::TextChanged => {
                    overlay.refresh_results(&self.services.history_service, now_ms);
                    cx.notify();
                }
                TextEditOutcome::SelectionChanged => {
                    cx.notify();
                }
                TextEditOutcome::Ignored => {}
            }
        }
        cx.stop_propagation();
    }

    /// Routes committed keyboard/IME text into the Ctrl+R fuzzy query input when open.
    pub(super) fn handle_history_overlay_committed_text(
        &mut self,
        text: &str,
        cx: &mut Context<Self>,
    ) {
        let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
        if let Some(overlay) = self.overlays.history_overlay.as_mut()
            && overlay.query.insert_single_line(text)
        {
            overlay.refresh_results(&self.services.history_service, now_ms);
            cx.notify();
        }
    }

    // --- Clear Command History Confirmation Modal ---

    /// Opens the bilingual Clear Command History confirmation modal (from Preferences or Command Palette).
    pub fn open_clear_history_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.clear_history_confirm_open || self.overlays.close_confirm_open {
            return;
        }
        self.overlays.clear_history_confirm_open = true;
        let i18n = self.i18n_snapshot();
        a11y::push_clear_history_confirm_modal_scope(
            &mut self.overlays.a11y,
            &i18n.msg(WorkbenchKey::HistoryClearTitle),
            &i18n.msg(WorkbenchKey::HistoryClearCancel),
            &i18n.msg(WorkbenchKey::HistoryClearConfirm),
        );
        let now = cx.background_executor().now();
        self.overlays
            .clear_history_confirm_motion
            .sync_overlay_policy(&self.chrome.motion);
        self.overlays
            .clear_history_confirm_motion
            .set_open_at(true, now);
        self.sync_pane_scroll_suppression(cx);
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    pub(super) fn handle_clear_history_confirm_action(
        &mut self,
        action: ClearHistoryConfirmAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.overlays.clear_history_confirm_open {
            return;
        }
        self.overlays.clear_history_confirm_open = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            FOCUS_SCOPE_CLEAR_HISTORY_CONFIRM,
            A11Y_NODE_CLEAR_HISTORY_DIALOG,
        );
        let now = cx.background_executor().now();
        self.overlays
            .clear_history_confirm_motion
            .set_open_at(false, now);
        self.sync_pane_scroll_suppression(cx);

        if action == ClearHistoryConfirmAction::Confirm {
            if self.services.history_service.is_in_memory() {
                let res = self.services.history_service.clear_all_in_memory();
                self.apply_clear_history_result(res, cx);
                return;
            }
            let svc = std::sync::Arc::clone(&self.services.history_service);
            let rt_handle = self.sessions.manager.runtime().handle().clone();
            let (tx, rx) = tokio::sync::oneshot::channel();
            rt_handle.spawn(async move {
                let res = svc.clear_all().await;
                let _ = tx.send(res);
            });
            cx.spawn(async move |this, cx| {
                let res = rx.await.unwrap_or(Err(HistoryStoreError::WorkerClosed));
                let _ = this.update(cx, |wb, cx| {
                    wb.apply_clear_history_result(res, cx);
                });
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn apply_clear_history_result(
        &mut self,
        result: Result<usize, HistoryStoreError>,
        cx: &mut Context<Self>,
    ) {
        self.state.terminal_ui.history_entry_count = self.services.history_service.cached_len();
        if let Some(overlay) = self.overlays.history_overlay.as_mut() {
            let now_ms = i64::try_from(unix_epoch_ms()).unwrap_or(i64::MAX);
            overlay.refresh_results(&self.services.history_service, now_ms);
        }
        let i18n = self.i18n_snapshot();
        match result {
            Ok(_) => {
                let msg = i18n.msg(WorkbenchKey::HistoryClearedToast);
                if let Some((_, sid)) = self.state.active_pane_and_session() {
                    self.show_session_notice(sid, SessionNotice::success(msg, 2_800), cx);
                }
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to clear command history");
                let err_str = err.to_string();
                let msg = i18n.fmt(WorkbenchKey::history_clear_failed_toast(err_str.as_str()));
                if let Some((_, sid)) = self.state.active_pane_and_session() {
                    self.show_session_notice(
                        sid,
                        SessionNotice {
                            level: NoticeLevel::Error,
                            message: msg,
                            transient_ms: 4_000,
                        },
                        cx,
                    );
                }
            }
        }
        cx.notify();
    }

    pub(super) fn handle_clear_history_confirm_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.handle_clear_history_confirm_action(ClearHistoryConfirmAction::Cancel, window, cx);
        } else if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            cx.notify();
        } else if (ks.key == "enter" || ks.key == "space") && no_cmd_mods && !ks.modifiers.shift {
            match self.overlays.a11y.focus_manager().focused() {
                Some(A11Y_NODE_CLEAR_HISTORY_CONFIRM) => {
                    self.handle_clear_history_confirm_action(
                        ClearHistoryConfirmAction::Confirm,
                        window,
                        cx,
                    );
                }
                _ => {
                    self.handle_clear_history_confirm_action(
                        ClearHistoryConfirmAction::Cancel,
                        window,
                        cx,
                    );
                }
            }
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_r_insert_clears_non_empty_prompt_and_leaves_empty_prompt_untouched() {
        assert!(!prompt_has_existing_input(None, None));
        assert!(!prompt_has_existing_input(Some(""), Some("")));
        assert!(prompt_has_existing_input(Some("git ch"), None));
        assert!(prompt_has_existing_input(None, Some("rm ")));

        let empty_prompt = build_history_insert_events("git checkout main", false, true);
        assert_eq!(
            empty_prompt,
            vec![TerminalInputEvent::Paste("git checkout main".to_string())]
        );

        let dirty_prompt = build_history_insert_events("git checkout main", true, true);
        assert_eq!(
            dirty_prompt,
            vec![
                TerminalInputEvent::RawBytes(PROMPT_CLEAR_LINE_BYTES.to_vec()),
                TerminalInputEvent::Paste("git checkout main".to_string()),
            ]
        );
    }

    #[test]
    fn ctrl_r_insert_and_run_protect_multiline_commands_with_and_without_bracketed_paste() {
        let multiline = "for f in *.rs; do\n  echo \"$f\"\ndone\r\n";

        // Bracketed paste ON: preserves internal newlines via Paste (never executes on Insert),
        // strips trailing CR/LF.
        let bp_insert = build_history_insert_events(multiline, false, true);
        assert_eq!(
            bp_insert,
            vec![TerminalInputEvent::Paste(
                "for f in *.rs; do\n  echo \"$f\"\ndone".to_string()
            )]
        );

        // Bracketed paste OFF: collapses internal CR/LF so non-bracketed shells never execute
        // the first line prematurely on Insert!
        let plain_insert = build_history_insert_events(multiline, true, false);
        assert_eq!(
            plain_insert,
            vec![
                TerminalInputEvent::RawBytes(PROMPT_CLEAR_LINE_BYTES.to_vec()),
                TerminalInputEvent::Paste("for f in *.rs; do  echo \"$f\" done".to_string()),
            ]
        );
        if let TerminalInputEvent::Paste(ref txt) = plain_insert[1] {
            assert!(!txt.contains('\n') && !txt.contains('\r'));
        }

        // Guarded Alt+Enter run bytes: clears partial `rm ` before running `ls -la`, and
        // wraps multiline commands in bracketed paste markers when `?2004h` is enabled.
        let run_dirty = build_history_run_bytes("ls -la\n", true, false);
        assert!(run_dirty.starts_with(PROMPT_CLEAR_LINE_BYTES));
        assert!(run_dirty.ends_with(b"ls -la\r"));

        let run_clean = build_history_run_bytes("ls -la", false, false);
        assert_eq!(run_clean, b"ls -la\r");

        let run_multiline_bp = build_history_run_bytes("echo a\necho b", true, true);
        assert!(run_multiline_bp.starts_with(PROMPT_CLEAR_LINE_BYTES));
        assert!(run_multiline_bp.ends_with(b"\x1b[200~echo a\necho b\x1b[201~\r"));
    }
}
