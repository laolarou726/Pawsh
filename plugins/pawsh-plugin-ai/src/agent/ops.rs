//! Async coordinator orchestration for approval-gated AI Agent Mode, bounded step execution,
//! structured JSONL audit logging, and hot-disable teardown on [`AiCoordinator`].

use crate::agent::audit::{
    AgentAuditEntry, AgentAuditEntrySpec, AgentStepKind, AgentUserDecision,
    DEFAULT_MAX_AUDIT_LOG_BYTES, DEFAULT_RECENT_AUDIT_LIMIT, agent_audit_log_path,
    append_audit_entry, clear_audit_log, open_audit_log_in_os, read_recent_audit_entries,
};
use crate::agent::executor::{
    McpToolExecParams, execute_mcp_tool_bounded_with_timeout, execute_read_file_bounded,
    execute_run_command_bounded, resolve_and_validate_read_file_path,
};
use crate::agent::i18n::AiAgentKey;
use crate::agent::state_machine::{
    AgentApprovalError, AgentApprovalInput, AgentProposedAction, AgentRunState, AgentRunStatus,
    AgentStepOutcome, AgentStepRecord, PreparedAgentStep, build_agent_system_prompt,
    parse_agent_model_response, prepare_mcp_tool_step, prepare_run_command_step,
};
use crate::i18n::AiKey;
use crate::safety::{
    AiCommandProposal, CommandHazardLevel, PreparedCommandAction, UserCommandIntent,
    evaluate_command_action,
};
use crate::state::{AiCoordinator, AiFeedback, AiInputFocus, AiMessage, AiOverlayMode};
use crate::streaming::{AiStreamPhase, StreamCancelToken, StreamingHandle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::TextEditState;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

impl AiCoordinator {
    /// Cancels any currently running approved Agent step execution immediately.
    pub fn cancel_active_agent_step(&self) {
        let handle = self.active_agent_step.lock().take();
        if let Some(h) = handle {
            h.cancel();
        }
    }

    /// Stops any active Agent run, cancels in-flight planning streams & step executions,
    /// and (when `plugin_disabled == true`) shuts down all spawned MCP stdio child processes.
    pub fn stop_agent_run_internal(self: &Arc<Self>, plugin_disabled: bool) -> Vec<HostAction> {
        self.agent_run_seq.fetch_add(1, Ordering::AcqRel);
        let _ = self.cancel_active_stream(!plugin_disabled);
        self.cancel_active_agent_step();
        if plugin_disabled {
            self.cancel_all_mcp_probes();
            self.mcp_manager.shutdown_all_sync();
        }

        let redactor = self.config.read().build_redactor();
        let (run_id, rec_opt) = {
            let mut ui = self.ui.write();
            let run_id = ui.agent.run_id.clone();
            let rec = ui.agent.stop_run(plugin_disabled, &redactor);
            ui.inputs.agent_typed_confirm = TextEditState::default();
            if plugin_disabled {
                ui.agent = AgentRunState::default();
                ui.audit_entries.clear();
                ui.audit_expanded = false;
                ui.mcp_ui.clear_runtime_state();
                ui.inputs.agent_goal = TextEditState::default();
                ui.inputs.clear_mcp_editor_inputs();
            }
            (run_id, rec)
        };

        if !plugin_disabled && let Some(rec) = rec_opt {
            self.record_audit_entry_async(&run_id, &rec);
        }
        vec![HostAction::NotifyPluginUi]
    }

    /// Handles Agent Mode & Audit Log UI messages.
    pub fn handle_agent_message(self: &Arc<Self>, msg: &AiMessage) -> Option<Vec<HostAction>> {
        let actions = match msg {
            AiMessage::StartAgentRun => self.start_agent_run_async(),
            AiMessage::ApproveAgentStep => self.approve_agent_step_async(),
            AiMessage::RejectAgentStep => self.reject_agent_step(),
            AiMessage::StopAgentRun => self.stop_agent_run_internal(false),
            AiMessage::ResetAgentRun => {
                let _ = self.stop_agent_run_internal(false);
                let mut ui = self.ui.write();
                ui.agent = AgentRunState::default();
                ui.inputs.agent_typed_confirm = TextEditState::default();
                ui.inputs.focused = Some(AiInputFocus::AgentGoal);
                ui.feedback = None;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ToggleAgentElevatedConfirmed => {
                let mut ui = self.ui.write();
                ui.agent.elevated_confirmed = !ui.agent.elevated_confirmed;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::InsertAgentCommand => self.insert_or_copy_pending_agent_command(false),
            AiMessage::CopyAgentCommand => self.insert_or_copy_pending_agent_command(true),
            AiMessage::ToggleAuditLogExpanded => {
                let opening = {
                    let mut ui = self.ui.write();
                    ui.audit_expanded = !ui.audit_expanded;
                    ui.audit_expanded
                };
                if opening {
                    self.load_recent_audit_entries_async();
                }
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::RefreshAuditLog => {
                self.load_recent_audit_entries_async();
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::OpenAuditLog => self.open_agent_audit_log_async(),
            AiMessage::ClearAuditLog => self.clear_agent_audit_log_async(),
            _ => return None,
        };
        Some(actions)
    }

    /// Starts a new approval-gated Agent Mode run from `inputs.agent_goal`.
    pub fn start_agent_run_async(self: &Arc<Self>) -> Vec<HostAction> {
        let goal = self.ui.read().inputs.agent_goal.text().trim().to_string();
        if goal.is_empty() {
            self.ui.write().feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiAgentKey::AgentErrorEmptyGoal)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        }

        let _ = self.cancel_active_stream(false);
        self.cancel_active_agent_step();
        let run_seq = self
            .agent_run_seq
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);

        {
            let cfg = self.config.read();
            let redactor = cfg.build_redactor();
            let mut ui = self.ui.write();
            let env_tier = ui.active_context.env_tier;
            ui.agent = AgentRunState::start(&goal, cfg.max_agent_steps, env_tier, &redactor);
            ui.inputs.agent_typed_confirm = TextEditState::default();
            ui.feedback = None;
        }

        self.spawn_agent_planning_turn_async(run_seq)
    }

    fn spawn_agent_planning_turn_async(self: &Arc<Self>, run_seq: u64) -> Vec<HostAction> {
        let Some(rt) = self.runtime.read().clone() else {
            let mut ui = self.ui.write();
            ui.agent.fail_planning(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        };

        let request_id = self.allocate_request_id();
        let (system_prompt, turns, provider, model, env_tier, cwd, is_local, servers) = {
            let cfg = self.config.read();
            let mut ui = self.ui.write();
            let ctx = ui.active_context.clone();
            let redactor = cfg.build_redactor();
            let safe_cwd = if cfg.include_cwd_context {
                ctx.cwd.as_deref().map(|c| redactor.redact(c))
            } else {
                None
            };
            let system_prompt = build_agent_system_prompt(
                &ctx.shell,
                ctx.os,
                ctx.env_tier,
                safe_cwd.as_deref(),
                ui.agent.max_steps,
                &cfg.mcp_servers,
                &ui.mcp_ui.discovered_tools,
            );
            let turns = ui.agent.conversation_turns.clone();
            ui.active_request_id = request_id;
            ui.busy = true;
            ui.stream.reset_for_stream(AiOverlayMode::Agent);
            (
                system_prompt,
                turns,
                cfg.provider,
                cfg.active_profile().model,
                ctx.env_tier,
                ctx.cwd,
                ctx.is_local,
                cfg.mcp_servers.clone(),
            )
        };

        let cancel = StreamCancelToken::new();
        let cancel_task = cancel.clone();
        let this = Arc::clone(self);
        let mut slot = self.active_stream.lock();
        let join = rt.spawn(async move {
            let mut last_notify: Option<Instant> = None;
            let res = this
                .service
                .agent_turn_streaming(&system_prompt, &turns, &cancel_task, |ev| {
                    this.apply_stream_event(request_id, ev, &mut last_notify);
                })
                .await;
            this.clear_stream_handle_if_matching(request_id);

            if !*this.active.read() || this.agent_run_seq.load(Ordering::Acquire) != run_seq {
                return;
            }

            let model_prices = this.config.read().model_prices.clone();
            let redactor = this.config.read().build_redactor();

            let completion = match res {
                Ok(c) => {
                    if let Some(u) = c.usage.as_ref()
                        && !u.is_empty()
                    {
                        let _ = this.ui.write().session_usage.record(
                            provider,
                            &model,
                            u,
                            &model_prices,
                        );
                    }
                    c
                }
                Err(err) => {
                    let mut ui = this.ui.write();
                    if ui.active_request_id == request_id {
                        ui.busy = false;
                        ui.stream.phase = AiStreamPhase::Idle;
                        ui.agent.fail_planning(err.to_string());
                        ui.feedback = Some(AiFeedback::Error(err.to_string()));
                    }
                    drop(ui);
                    this.pending_stream_flush.store(false, Ordering::Release);
                    this.notify_ui();
                    return;
                }
            };

            if completion.cancelled {
                let mut ui = this.ui.write();
                if ui.active_request_id == request_id {
                    ui.busy = false;
                    ui.stream.phase = AiStreamPhase::Stopped;
                }
                drop(ui);
                this.pending_stream_flush.store(false, Ordering::Release);
                this.notify_ui();
                return;
            }

            // Strictly parse structured model step — NEVER auto-execute!
            let parsed = match parse_agent_model_response(&completion.text) {
                Ok(p) => p,
                Err(parse_err) => {
                    let msg = parse_err.to_string();
                    let mut ui = this.ui.write();
                    if ui.active_request_id == request_id {
                        ui.busy = false;
                        ui.stream.phase = AiStreamPhase::Completed;
                        ui.agent.fail_planning(msg.clone());
                        ui.feedback = Some(AiFeedback::Error(msg));
                    }
                    drop(ui);
                    this.pending_stream_flush.store(false, Ordering::Release);
                    this.notify_ui();
                    return;
                }
            };

            // Prepare step off the UI thread (e.g. resolve & stat ReadFile path before approval!).
            let prepared_result: Result<Result<PreparedAgentStep, String>, String> =
                match parsed.step {
                    AgentProposedAction::RunCommand { command, rationale } => {
                        Ok(Ok(prepare_run_command_step(
                            &command,
                            &rationale,
                            env_tier,
                            cwd.clone(),
                            is_local,
                            env_tier.is_elevated(),
                        )))
                    }
                    AgentProposedAction::ReadFile {
                        path,
                        max_lines,
                        rationale,
                    } => {
                        let cwd_clone = cwd.clone();
                        let path_clone = path.clone();
                        let stat_timeout = this.config.read().max_agent_timeout();
                        let stat_fut = tokio::task::spawn_blocking(move || {
                            resolve_and_validate_read_file_path(&path_clone, cwd_clone.as_deref())
                        });
                        let stat_res = tokio::select! {
                            biased;
                            () = cancel_task.cancelled() => return,
                            res = tokio::time::timeout(stat_timeout, stat_fut) => res,
                        };
                        match stat_res {
                            Ok(Ok(Ok((resolved_path, size_bytes)))) => {
                                Ok(Ok(PreparedAgentStep::ReadFile {
                                    requested_path: path,
                                    resolved_path,
                                    max_lines,
                                    rationale,
                                    file_size_bytes: Some(size_bytes),
                                }))
                            }
                            Ok(Ok(Err(err))) => Err(err.to_string()),
                            Ok(Err(err)) => Err(format!("file validation task failed: {err}")),
                            Err(_) => Err(format!(
                                "file validation timed out after {}s",
                                stat_timeout.as_secs()
                            )),
                        }
                    }
                    AgentProposedAction::McpTool {
                        server,
                        tool,
                        arguments,
                        rationale,
                    } => match prepare_mcp_tool_step(
                        &servers, &server, &tool, arguments, &rationale, &redactor,
                    ) {
                        Ok(step) => Ok(Ok(step)),
                        Err(err) => Err(err),
                    },
                    AgentProposedAction::Complete { summary } => Ok(Err(summary)),
                };

            let audit_to_write = {
                let mut ui = this.ui.write();
                if ui.active_request_id != request_id
                    || this.agent_run_seq.load(Ordering::Acquire) != run_seq
                {
                    return;
                }
                ui.busy = false;
                ui.stream.phase = AiStreamPhase::Completed;
                ui.stream.visible_text.clone_from(&completion.text);
                ui.stream.reasoning_text = completion.reasoning;
                ui.inputs.agent_typed_confirm = TextEditState::default();

                match prepared_result {
                    Ok(step_or_complete) => {
                        let run_id = ui.agent.run_id.clone();
                        ui.agent
                            .apply_model_proposal(
                                &completion.text,
                                parsed.plan,
                                step_or_complete,
                                &redactor,
                            )
                            .map(|rec| (run_id, rec))
                    }
                    Err(prep_err) => {
                        let safe_err = redactor.redact(&prep_err);
                        ui.agent.fail_planning(safe_err.clone());
                        ui.feedback = Some(AiFeedback::Error(safe_err));
                        None
                    }
                }
            };

            if let Some((run_id, rec)) = audit_to_write {
                this.record_audit_entry_async(&run_id, &rec);
            }
            this.pending_stream_flush.store(false, Ordering::Release);
            this.notify_ui();
        });

        *slot = Some(StreamingHandle::new(
            request_id,
            cancel,
            Some(join.abort_handle()),
        ));
        drop(slot);
        vec![HostAction::NotifyPluginUi]
    }

    /// Executes the currently pending Agent step ONLY after passing [`validate_step_approval`].
    pub fn approve_agent_step_async(self: &Arc<Self>) -> Vec<HostAction> {
        let run_seq = self.agent_run_seq.load(Ordering::Acquire);
        let (step_index, step, run_id) = {
            let mut ui = self.ui.write();
            let approval_input = AgentApprovalInput {
                explicit_approved: true,
                elevated_confirmed: ui.agent.elevated_confirmed,
                typed_confirmation: ui.inputs.agent_typed_confirm.text().to_string(),
            };
            match ui.agent.approve_pending_step(&approval_input) {
                Ok((idx, step)) => {
                    ui.inputs.agent_typed_confirm = TextEditState::default();
                    ui.feedback = None;
                    (idx, step, ui.agent.run_id.clone())
                }
                Err(err) => {
                    ui.feedback = Some(AiFeedback::Error(localize_agent_approval_error(&err)));
                    return vec![HostAction::NotifyPluginUi];
                }
            }
        };

        let Some(rt) = self.runtime.read().clone() else {
            let redactor = self.config.read().build_redactor();
            let mut ui = self.ui.write();
            let outcome = AgentStepOutcome {
                succeeded: false,
                exit_code: None,
                redacted_output: String::new(),
                redacted_secrets_count: 0,
                error: Some(
                    pawsh_core::global_i18n()
                        .msg(AiKey::ErrorRuntimeUnavailable)
                        .into_owned(),
                ),
                timed_out: false,
                duration_ms: 0,
            };
            let _ = ui.agent.finish_executing_step(&outcome, &redactor);
            return vec![HostAction::NotifyPluginUi];
        };

        self.cancel_active_agent_step();
        let exec_id = self.allocate_request_id();
        let cancel = StreamCancelToken::new();
        let cancel_task = cancel.clone();
        let this = Arc::clone(self);
        let cfg_snap = self.config.read().clone();
        let redactor = cfg_snap.build_redactor();

        let mut slot = self.active_agent_step.lock();
        let join = rt.spawn(async move {
            let step_timeout = cfg_snap.max_agent_timeout();
            let outcome = match step {
                PreparedAgentStep::RunCommand { command, cwd, .. } => {
                    match execute_run_command_bounded(
                        &command,
                        cwd.as_deref(),
                        step_timeout,
                        &cancel_task,
                        &redactor,
                    )
                    .await
                    {
                        Ok(out) => out,
                        Err(crate::agent::AgentExecError::Cancelled) => return,
                        Err(err) => AgentStepOutcome {
                            succeeded: false,
                            exit_code: None,
                            redacted_output: String::new(),
                            redacted_secrets_count: 0,
                            error: Some(err.to_string()),
                            timed_out: false,
                            duration_ms: 0,
                        },
                    }
                }
                PreparedAgentStep::ReadFile {
                    resolved_path,
                    max_lines,
                    ..
                } => {
                    let started = Instant::now();
                    let redactor_clone = cfg_snap.build_redactor();
                    let read_fut = tokio::task::spawn_blocking(move || {
                        execute_read_file_bounded(&resolved_path, max_lines, &redactor_clone)
                    });
                    let read_res = tokio::select! {
                        biased;
                        () = cancel_task.cancelled() => return,
                        res = tokio::time::timeout(step_timeout, read_fut) => res,
                    };
                    match read_res {
                        Ok(Ok(Ok(out))) => out,
                        Ok(Ok(Err(err))) => AgentStepOutcome {
                            succeeded: false,
                            exit_code: None,
                            redacted_output: String::new(),
                            redacted_secrets_count: 0,
                            error: Some(err.to_string()),
                            timed_out: false,
                            duration_ms: u64::try_from(started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                        },
                        Ok(Err(err)) => AgentStepOutcome {
                            succeeded: false,
                            exit_code: None,
                            redacted_output: String::new(),
                            redacted_secrets_count: 0,
                            error: Some(format!("file read task failed: {err}")),
                            timed_out: false,
                            duration_ms: u64::try_from(started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                        },
                        Err(_) => AgentStepOutcome {
                            succeeded: false,
                            exit_code: None,
                            redacted_output: String::new(),
                            redacted_secrets_count: 0,
                            error: Some(format!(
                                "file read timed out after {}s",
                                step_timeout.as_secs()
                            )),
                            timed_out: true,
                            duration_ms: u64::try_from(started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                        },
                    }
                }
                PreparedAgentStep::McpTool {
                    server_id,
                    tool,
                    arguments,
                    ..
                } => {
                    if let Some(server) = cfg_snap
                        .mcp_servers
                        .iter()
                        .find(|s| s.id == server_id)
                        .cloned()
                    {
                        match this.service.get_mcp_auth_secret(&server.id).await {
                            Ok(auth_secret) => {
                                execute_mcp_tool_bounded_with_timeout(
                                    McpToolExecParams {
                                        manager: &this.mcp_manager,
                                        server: &server,
                                        allow_insecure_http: cfg_snap.allow_insecure_http,
                                        auth_secret,
                                        tool: &tool,
                                        arguments,
                                    },
                                    step_timeout,
                                    &cancel_task,
                                    &redactor,
                                )
                                .await
                            }
                            Err(err) => AgentStepOutcome {
                                succeeded: false,
                                exit_code: None,
                                redacted_output: String::new(),
                                redacted_secrets_count: 0,
                                error: Some(redactor.redact(&err.to_string())),
                                timed_out: false,
                                duration_ms: 0,
                            },
                        }
                    } else {
                        AgentStepOutcome {
                            succeeded: false,
                            exit_code: None,
                            redacted_output: String::new(),
                            redacted_secrets_count: 0,
                            error: Some("configured MCP server no longer exists".to_string()),
                            timed_out: false,
                            duration_ms: 0,
                        }
                    }
                }
            };

            // Clear handle if matching (disarming abort handle so subsequent spawns aren't aborted).
            {
                let mut guard = this.active_agent_step.lock();
                if guard.as_ref().is_some_and(|h| h.request_id() == exec_id)
                    && let Some(h) = guard.take()
                {
                    h.disarm_on_completion();
                }
            }

            if !*this.active.read()
                || cancel_task.is_cancelled()
                || this.agent_run_seq.load(Ordering::Acquire) != run_seq
            {
                return;
            }

            let (rec_opt, should_continue) = {
                let mut ui = this.ui.write();
                match ui.agent.finish_executing_step(&outcome, &redactor) {
                    Some((rec, cont)) => (Some(rec), cont),
                    None => (None, false),
                }
            };
            let _ = step_index;

            if let Some(rec) = rec_opt {
                this.record_audit_entry_async(&run_id, &rec);
            }
            this.notify_ui();

            if should_continue && *this.active.read() {
                let _ = this.spawn_agent_planning_turn_async(run_seq);
            }
        });

        *slot = Some(StreamingHandle::new(
            exec_id,
            cancel,
            Some(join.abort_handle()),
        ));
        drop(slot);
        vec![HostAction::NotifyPluginUi]
    }

    /// Rejects the pending step, logs `Rejected` to the audit log, and immediately stops the run.
    pub fn reject_agent_step(self: &Arc<Self>) -> Vec<HostAction> {
        self.agent_run_seq.fetch_add(1, Ordering::AcqRel);
        let redactor = self.config.read().build_redactor();
        let (run_id, rec_opt) = {
            let mut ui = self.ui.write();
            let run_id = ui.agent.run_id.clone();
            let rec = ui.agent.reject_pending_step(&redactor);
            ui.inputs.agent_typed_confirm = TextEditState::default();
            (run_id, rec)
        };
        if let Some(rec) = rec_opt {
            self.record_audit_entry_async(&run_id, &rec);
        }
        vec![HostAction::NotifyPluginUi]
    }

    /// Safely inserts (never presses Enter!) or copies the pending `RunCommand` step.
    fn insert_or_copy_pending_agent_command(&self, copy_only: bool) -> Vec<HostAction> {
        let mut ui = self.ui.write();
        let Some(PreparedAgentStep::RunCommand {
            command,
            rationale,
            env_tier,
            ..
        }) = ui.agent.pending_step.clone()
        else {
            return Vec::new();
        };
        let proposal = AiCommandProposal::new(command, rationale, Vec::new(), env_tier);
        let intent = if copy_only {
            UserCommandIntent::CopyToClipboard
        } else {
            UserCommandIntent::InsertIntoPrompt {
                elevated_confirmed: ui.agent.elevated_confirmed,
            }
        };
        let sid = ui.active_context.session_id;
        let pane_id = ui.active_context.pane_id;
        match evaluate_command_action(&proposal, intent) {
            Ok(prepared) => {
                let is_insert = matches!(prepared, PreparedCommandAction::InsertBytes(_));
                let feedback_key = if copy_only {
                    AiKey::FeedbackCopied
                } else {
                    AiKey::FeedbackInserted
                };
                let Some(host_action) = prepared.into_host_action(sid) else {
                    ui.feedback = Some(AiFeedback::Error(
                        pawsh_core::global_i18n()
                            .msg(AiKey::FeedbackNoActiveSession)
                            .into_owned(),
                    ));
                    return vec![HostAction::NotifyPluginUi];
                };
                let mut actions = vec![host_action];
                if is_insert {
                    ui.inputs.focused = None;
                    if let Some(pid) = pane_id {
                        actions.push(HostAction::FocusPane(pid));
                    }
                }
                ui.feedback = Some(AiFeedback::Success(
                    pawsh_core::global_i18n().msg(feedback_key).into_owned(),
                ));
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            Err(err) => {
                ui.feedback = Some(AiFeedback::Error(err.to_string()));
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    /// Appends one P1.5-redacted [`AgentAuditEntry`] to `<config>/ai-agent-audit.jsonl` off the UI
    /// thread and updates the in-memory recent audit list.
    pub fn record_audit_entry_async(self: &Arc<Self>, run_id: &str, rec: &AgentStepRecord) {
        let cfg_root = self.config_root.read().clone();
        let redactor = self.config.read().build_redactor();
        let outcome_str = rec.outcome.as_ref().map_or_else(
            || rec.decision.as_str().to_string(),
            AgentStepOutcome::audit_outcome_label,
        );
        let exit_code = rec.outcome.as_ref().and_then(|o| o.exit_code);
        let extra_redacted = rec.outcome.as_ref().map_or(0, |o| o.redacted_secrets_count);
        let entry = AgentAuditEntry::new_redacted(
            AgentAuditEntrySpec {
                run_id,
                step_index: rec.step_index,
                step_kind: rec.kind,
                target: &rec.target_summary,
                rationale: &rec.rationale,
                hazard_level: rec.hazard_level,
                env_tag: rec.env_tier.label(),
                decision: rec.decision,
                outcome: &outcome_str,
                exit_code,
                extra_redacted_count: extra_redacted,
            },
            &redactor,
        );

        {
            let mut ui = self.ui.write();
            ui.audit_entries.insert(0, entry.clone());
            ui.audit_entries.truncate(DEFAULT_RECENT_AUDIT_LIMIT);
        }

        if cfg_root.as_os_str().is_empty() {
            return;
        }
        let path = agent_audit_log_path(&cfg_root);
        let audit_lock = Arc::clone(&self.audit_io_lock);
        let write_job = move || {
            let _guard = audit_lock.lock();
            if let Err(err) =
                append_audit_entry(&path, &entry, &redactor, DEFAULT_MAX_AUDIT_LOG_BYTES)
            {
                tracing::warn!(%err, path = %path.display(), "failed writing AI agent audit log");
            }
        };
        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            rt.spawn_blocking(write_job);
        } else {
            write_job();
        }
    }

    /// Loads recent audit log entries from disk off the UI thread.
    pub fn load_recent_audit_entries_async(self: &Arc<Self>) {
        if !*self.active.read() {
            return;
        }
        let cfg_root = self.config_root.read().clone();
        if cfg_root.as_os_str().is_empty() {
            return;
        }
        let path = agent_audit_log_path(&cfg_root);
        let this = Arc::clone(self);
        let audit_lock = Arc::clone(&self.audit_io_lock);
        let run = move || {
            let entries_res = {
                let _guard = audit_lock.lock();
                read_recent_audit_entries(&path, DEFAULT_RECENT_AUDIT_LIMIT)
            };
            if let Ok(entries) = entries_res {
                if !*this.active.read() {
                    return;
                }
                this.ui.write().audit_entries = entries;
                this.notify_ui();
            }
        };
        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            rt.spawn_blocking(run);
        } else {
            run();
        }
    }

    fn open_agent_audit_log_async(self: &Arc<Self>) -> Vec<HostAction> {
        let cfg_root = self.config_root.read().clone();
        if cfg_root.as_os_str().is_empty() {
            return Vec::new();
        }
        let path = agent_audit_log_path(&cfg_root);
        let this = Arc::clone(self);
        let run = move || {
            let feedback = match open_audit_log_in_os(&path) {
                Ok(()) => AiFeedback::Info(
                    pawsh_core::global_i18n()
                        .msg(AiAgentKey::AuditOpenedFeedback)
                        .into_owned(),
                ),
                Err(err) => AiFeedback::Error(err.to_string()),
            };
            if *this.active.read() {
                this.ui.write().feedback = Some(feedback);
                this.notify_ui();
            }
        };
        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            rt.spawn_blocking(run);
        } else {
            run();
        }
        vec![HostAction::NotifyPluginUi]
    }

    fn clear_agent_audit_log_async(self: &Arc<Self>) -> Vec<HostAction> {
        let cfg_root = self.config_root.read().clone();
        self.ui.write().audit_entries.clear();
        if cfg_root.as_os_str().is_empty() {
            return vec![HostAction::NotifyPluginUi];
        }
        let path = agent_audit_log_path(&cfg_root);
        let this = Arc::clone(self);
        let audit_lock = Arc::clone(&self.audit_io_lock);
        let run = move || {
            let clear_res = {
                let _guard = audit_lock.lock();
                clear_audit_log(&path)
            };
            let feedback = match clear_res {
                Ok(()) => AiFeedback::Info(
                    pawsh_core::global_i18n()
                        .msg(AiAgentKey::AuditClearedFeedback)
                        .into_owned(),
                ),
                Err(err) => AiFeedback::Error(err.to_string()),
            };
            if *this.active.read() {
                this.ui.write().feedback = Some(feedback);
                this.notify_ui();
            }
        };
        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            rt.spawn_blocking(run);
        } else {
            run();
        }
        vec![HostAction::NotifyPluginUi]
    }

    /// Utility verifying whether the active Agent Mode run is waiting on a step approval.
    pub fn has_pending_agent_step(&self) -> bool {
        self.ui.read().agent.status == AgentRunStatus::AwaitingApproval
    }
}

/// Localizes [`AgentApprovalError`] cleanly in `en` and `zh-CN`.
pub fn localize_agent_approval_error(err: &AgentApprovalError) -> String {
    let i18n = pawsh_core::global_i18n();
    match err {
        AgentApprovalError::ExplicitApprovalRequired => {
            i18n.msg(AiAgentKey::AgentErrExplicitApproval).into_owned()
        }
        AgentApprovalError::ElevatedConfirmationRequired => {
            i18n.msg(AiAgentKey::AgentErrElevatedConfirm).into_owned()
        }
        AgentApprovalError::TypedConfirmationRequired { expected } => {
            i18n.fmt(AiAgentKey::agent_err_typed_confirm(expected))
        }
        AgentApprovalError::RemoteSessionLocalExecBlocked => {
            i18n.msg(AiAgentKey::AgentErrRemoteLocalExec).into_owned()
        }
        AgentApprovalError::McpToolDenied { server, tool } => {
            i18n.fmt(AiAgentKey::agent_err_mcp_tool_denied(tool, server))
        }
        AgentApprovalError::NoPendingStep => {
            i18n.msg(AiAgentKey::AgentErrNoPendingStep).into_owned()
        }
    }
}

/// Maps [`CommandHazardLevel`] to its bilingual [`AiAgentKey`] label.
#[inline]
pub const fn hazard_level_key(level: CommandHazardLevel) -> AiAgentKey {
    match level {
        CommandHazardLevel::Safe => AiAgentKey::HazardSafe,
        CommandHazardLevel::Caution => AiAgentKey::HazardCaution,
        CommandHazardLevel::Dangerous => AiAgentKey::HazardDangerous,
        CommandHazardLevel::Critical => AiAgentKey::HazardCritical,
    }
}

/// Maps [`AgentStepKind`] to its bilingual [`AiAgentKey`] label.
#[inline]
pub const fn step_kind_key(kind: AgentStepKind) -> AiAgentKey {
    match kind {
        AgentStepKind::RunCommand => AiAgentKey::AgentStepKindCommand,
        AgentStepKind::ReadFile => AiAgentKey::AgentStepKindReadFile,
        AgentStepKind::McpTool => AiAgentKey::AgentStepKindMcpTool,
        AgentStepKind::Complete => AiAgentKey::AgentStepKindComplete,
    }
}

/// Maps [`AgentUserDecision`] to its bilingual [`AiAgentKey`] label.
#[inline]
pub const fn decision_key(decision: AgentUserDecision) -> AiAgentKey {
    match decision {
        AgentUserDecision::Approved => AiAgentKey::AuditDecisionApproved,
        AgentUserDecision::Rejected => AiAgentKey::AuditDecisionRejected,
        AgentUserDecision::Cancelled => AiAgentKey::AuditDecisionCancelled,
        AgentUserDecision::TimedOut => AiAgentKey::AuditDecisionTimedOut,
        AgentUserDecision::Blocked => AiAgentKey::AuditDecisionBlocked,
    }
}
