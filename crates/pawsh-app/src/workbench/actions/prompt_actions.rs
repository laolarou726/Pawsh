//! Core OSC 133 prompt navigation and command actions (`P2.1`):
//! `core.prev_prompt`, `core.next_prompt`, `core.select_last_output`, `core.copy_last_output`,
//! `core.copy_last_command`, `core.rerun_last_command`, and guarded Command-Block Rerun.
//!
//! Works identically in full builds and `--no-default-features` Core builds; whenever an active
//! `ON_COMMAND_INTERCEPT` plugin (such as `pawsh.env_isolation`) is loaded, EVERY rerun path
//! (`core.rerun_last_command` and Command-Block overlay **Rerun**) evaluates the exact same
//! `CommandExecutionContext` guard before writing a single byte to the PTY/SSH transport.

use super::{
    CopyLastCommand, CopyLastOutput, NextPrompt, PrevPrompt, RerunLastCommand, SelectLastOutput,
};
use crate::i18n::WorkbenchKey;
use crate::terminal_pane::TerminalPaneView;
use crate::workbench::PawshWorkbench;
use crate::workbench::workspace_persistence::unix_epoch_ms;
use gpui_kit::{ClipboardItem, Context, Window};
use pawsh_core::{CommandBlockId, PaneId, SessionId, SessionNotice, TerminalInputEvent};
use pawsh_plugin_api::{
    CommandExecutionContext, CommandInterceptDecision, HookFlags, ObserverInterest,
    TerminalRawChunkEvent,
};
use pawsh_term::{PromptJumpOutcome, SelectOutputOutcome};

/// Encodes a shell command string into PTY execution bytes terminated by a single `\r`.
#[must_use]
pub fn encode_rerun_command_bytes(command: &str) -> Vec<u8> {
    let trimmed = command.trim_end_matches(['\r', '\n']);
    let mut bytes = Vec::with_capacity(trimmed.len().saturating_add(1));
    bytes.extend_from_slice(trimmed.as_bytes());
    bytes.push(b'\r');
    bytes
}

impl PawshWorkbench {
    #[inline]
    pub(crate) fn prompt_action_blocked_by_modal(&self) -> bool {
        self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
            || self.overlays.history_overlay.is_some()
            || self.overlays.clear_history_confirm_open
            || self.state.active_overlay.is_some()
            || self.state.settings_open
    }

    /// `core.prev_prompt`: jump viewport up to the previous OSC 133 prompt mark.
    pub fn act_prev_prompt(
        &mut self,
        _: &PrevPrompt,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_action_blocked_by_modal() {
            return;
        }
        let Some((pane_id, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() else {
            return;
        };
        let outcome = pane.update(cx, TerminalPaneView::jump_to_prev_prompt);
        let i18n = self.i18n_snapshot();
        match outcome {
            PromptJumpOutcome::NoMarks => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoMarks), 3000),
                    cx,
                );
            }
            PromptJumpOutcome::AtFirstPrompt => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavAtFirst), 2000),
                    cx,
                );
            }
            PromptJumpOutcome::Jumped { .. }
            | PromptJumpOutcome::JumpedToBottom
            | PromptJumpOutcome::AtLastPrompt => {}
        }
    }

    /// `core.next_prompt`: jump viewport down to the next OSC 133 prompt mark or live bottom.
    pub fn act_next_prompt(
        &mut self,
        _: &NextPrompt,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_action_blocked_by_modal() {
            return;
        }
        let Some((pane_id, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() else {
            return;
        };
        let outcome = pane.update(cx, TerminalPaneView::jump_to_next_prompt);
        let i18n = self.i18n_snapshot();
        match outcome {
            PromptJumpOutcome::NoMarks => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoMarks), 3000),
                    cx,
                );
            }
            PromptJumpOutcome::AtLastPrompt => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavAtLast), 2000),
                    cx,
                );
            }
            PromptJumpOutcome::Jumped { .. }
            | PromptJumpOutcome::JumpedToBottom
            | PromptJumpOutcome::AtFirstPrompt => {}
        }
    }

    /// `core.select_last_output`: select the `C..D` output span of the last completed command.
    pub fn act_select_last_output(
        &mut self,
        _: &SelectLastOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_action_blocked_by_modal() {
            return;
        }
        let Some((pane_id, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(pane) = self.sessions.pane_views.get(&pane_id).cloned() else {
            return;
        };
        let outcome = pane.update(cx, TerminalPaneView::select_last_output);
        let i18n = self.i18n_snapshot();
        match outcome {
            SelectOutputOutcome::Selected { .. } => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavSelectedOutput), 2200),
                    cx,
                );
            }
            SelectOutputOutcome::EmptyOutput { .. } => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavEmptyOutput), 2600),
                    cx,
                );
            }
            SelectOutputOutcome::NoCompletedCommand => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoCompletedOutput), 3000),
                    cx,
                );
            }
        }
    }

    /// `core.copy_last_output`: copy the last completed command block's output (`C..D`) to clipboard.
    pub fn act_copy_last_output(
        &mut self,
        _: &CopyLastOutput,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_action_blocked_by_modal() {
            return;
        }
        let Some((_, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(worker) = self.sessions.manager.get(session_id).cloned() else {
            return;
        };
        let i18n = self.i18n_snapshot();
        match worker.last_completed_output() {
            Some((_, output)) if !output.is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(output));
                self.show_session_notice(
                    session_id,
                    SessionNotice::success(i18n.msg(WorkbenchKey::PromptNavCopiedOutput), 2500),
                    cx,
                );
            }
            Some(_) => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavEmptyOutput), 2600),
                    cx,
                );
            }
            None => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoCompletedOutput), 3000),
                    cx,
                );
            }
        }
    }

    /// `core.copy_last_command`: copy the last executed command text (`B..C`) to clipboard.
    pub fn act_copy_last_command(
        &mut self,
        _: &CopyLastCommand,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_action_blocked_by_modal() {
            return;
        }
        let Some((_, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(worker) = self.sessions.manager.get(session_id).cloned() else {
            return;
        };
        let i18n = self.i18n_snapshot();
        match worker.last_executed_command() {
            Some((_, cmd)) if !cmd.trim().is_empty() => {
                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                self.show_session_notice(
                    session_id,
                    SessionNotice::success(i18n.msg(WorkbenchKey::PromptNavCopiedCommand), 2500),
                    cx,
                );
            }
            _ => {
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoLastCommand), 3000),
                    cx,
                );
            }
        }
    }

    /// `core.rerun_last_command`: re-execute the last executed command in the active pane,
    /// ALWAYS routed through the active `ON_COMMAND_INTERCEPT` / `env_isolation` command guard.
    pub fn act_rerun_last_command(
        &mut self,
        _: &RerunLastCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prompt_action_blocked_by_modal() {
            return;
        }
        let Some((pane_id, session_id)) = self.state.active_pane_and_session() else {
            return;
        };
        let Some(worker) = self.sessions.manager.get(session_id).cloned() else {
            return;
        };
        match worker.last_executed_command() {
            Some((_, cmd)) if !cmd.trim().is_empty() => {
                self.execute_guarded_command_rerun(session_id, Some(pane_id), &cmd, window, cx);
            }
            _ => {
                let i18n = self.i18n_snapshot();
                self.show_session_notice(
                    session_id,
                    SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoLastCommand), 3000),
                    cx,
                );
            }
        }
    }

    /// Handles [`pawsh_plugin_api::HostAction::RerunCommandBlock`] emitted by the Command Blocks
    /// overlay **Rerun** button, routing through the exact same guarded execution pipeline.
    pub(super) fn rerun_command_block(
        &mut self,
        session_id: SessionId,
        block_id: CommandBlockId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.overlays.close_confirm_open
            || self.overlays.command_guard_pending.is_some()
            || self.overlays.mcp_approval_pending.is_some()
            || self.sessions.active_transfer.is_some()
            || self.has_blocking_launch_modal()
        {
            return;
        }
        let Some(worker) = self.sessions.manager.get(session_id).cloned() else {
            return;
        };
        let pane_id = self.tab_and_pane_for_session(session_id).map(|(_, p)| p);
        let cmd = worker
            .extract_block_command(block_id)
            .filter(|s| !s.trim().is_empty());
        if let Some(command) = cmd {
            self.execute_guarded_command_rerun(session_id, pane_id, &command, window, cx);
        } else {
            let i18n = self.i18n_snapshot();
            self.show_session_notice(
                session_id,
                SessionNotice::info(i18n.msg(WorkbenchKey::PromptNavNoLastCommand), 3000),
                cx,
            );
        }
    }

    /// Unified command-rerun pipeline shared by `core.rerun_last_command` and
    /// `HostAction::RerunCommandBlock`:
    /// 1. Refuses injection into full-screen alternate-screen applications.
    /// 2. Evaluates `PluginHost::evaluate_command_intercept` (`pawsh.env_isolation` PROD/STAGING
    ///    guard and any external `ON_COMMAND_INTERCEPT` plugin) before writing any bytes.
    /// 3. Opens the Z5 dangerous-command guard modal on `Confirm` / `Block` (holding zero-sent
    ///    `RawBytes` until explicit confirmation), or dispatches immediately on `Allow`.
    pub(crate) fn execute_guarded_command_rerun(
        &mut self,
        session_id: SessionId,
        pane_id: Option<PaneId>,
        command: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean_cmd = command.trim_end_matches(['\r', '\n']).to_string();
        if clean_cmd.trim().is_empty() {
            return;
        }

        let target_pane = pane_id
            .and_then(|pid| self.sessions.pane_views.get(&pid).cloned())
            .or_else(|| self.find_pane_entity_by_session(session_id));
        if target_pane
            .as_ref()
            .is_some_and(|p| p.read(cx).in_alt_screen())
        {
            let i18n = self.i18n_snapshot();
            self.show_session_notice(
                session_id,
                SessionNotice::warning(i18n.msg(WorkbenchKey::PromptNavRerunAltScreen), 3000),
                cx,
            );
            return;
        }

        if self
            .services
            .plugin_host
            .hook_mask()
            .is_active(HookFlags::ON_COMMAND_INTERCEPT)
        {
            let meta = self.state.sessions.get(&session_id).cloned();
            let env_style = meta
                .as_ref()
                .and_then(|m| self.resolve_env_style_for_session(session_id, &m.target));
            let env_tag = env_style
                .as_ref()
                .map(|s| s.id.clone())
                .or_else(|| meta.as_ref().and_then(|m| m.target.env_tag.clone()));
            let ctx = CommandExecutionContext {
                session_id,
                pane_id,
                command: clean_cmd.clone(),
                cwd: meta.as_ref().and_then(|m| m.cwd.clone()),
                transport_id: meta
                    .as_ref()
                    .map_or_default(|m| m.target.transport_id.clone()),
                session_label: meta.as_ref().map_or_default(|m| m.title.clone()),
                env_tag,
                from_paste: false,
            };
            let decision = self.services.plugin_host.evaluate_command_intercept(&ctx);
            if !matches!(decision, CommandInterceptDecision::Allow) {
                let rerun_bytes = encode_rerun_command_bytes(&clean_cmd);
                let resolved_pane = pane_id
                    .or_else(|| self.tab_and_pane_for_session(session_id).map(|(_, p)| p))
                    .or_else(|| self.state.active_pane_and_session().map(|(p, _)| p))
                    .unwrap_or_default();
                self.open_command_guard_modal_req(
                    crate::workbench::command_guard::CommandGuardModalRequest {
                        session_id,
                        pane_id: resolved_pane,
                        command: clean_cmd,
                        env_style: env_style.as_ref(),
                        fallback_env_tag: meta.and_then(|m| m.target.env_tag),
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

        let pane_cwd_hint = target_pane
            .as_ref()
            .and_then(|p| p.read(cx).active_prompt_snapshot())
            .and_then(|s| s.cwd_hint.map(|c| c.to_string()));
        if let Some(meta) = self.state.sessions.get_mut(&session_id) {
            meta.last_submitted_raw_command = Some(clean_cmd.clone());
        }
        let bytes = encode_rerun_command_bytes(&clean_cmd);
        self.write_rerun_bytes_to_session(session_id, pane_id, bytes, cx);
        if self.record_programmatic_non_osc133_command(session_id, &clean_cmd, pane_cwd_hint) {
            cx.notify();
        }
    }

    /// Writes validated rerun command bytes to `session_id`, notifying `RAW_INPUT` observers
    /// and scrolling the target pane back to live bottom so execution output is visible.
    pub(crate) fn write_rerun_bytes_to_session(
        &mut self,
        session_id: SessionId,
        pane_id: Option<PaneId>,
        bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        if bytes.is_empty() {
            return;
        }
        self.sessions.command_line_tracker.clear(session_id);
        if self
            .services
            .plugin_host
            .output_observers()
            .has_interest(ObserverInterest::RAW_INPUT)
        {
            self.services
                .plugin_host
                .dispatch_raw_input(&TerminalRawChunkEvent {
                    session_id,
                    is_output: false,
                    bytes: bytes.clone(),
                    timestamp_ms: unix_epoch_ms(),
                });
        }
        if self.sessions.manager.get(session_id).is_some() {
            self.sessions.manager.write_bytes(session_id, bytes);
        } else {
            let _ = self
                .services
                .workspace_hub
                .send_to_session(session_id, &bytes);
        }
        let target_pane = pane_id
            .and_then(|pid| self.sessions.pane_views.get(&pid).cloned())
            .or_else(|| self.find_pane_entity_by_session(session_id));
        if let Some(pane) = target_pane {
            pane.update(cx, TerminalPaneView::scroll_to_bottom);
        }
    }
}
