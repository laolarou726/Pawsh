//! Async chat orchestration, persistence I/O, terminal context refresh, and safe Markdown code
//! block insertion/copy handlers on [`AiCoordinator`] for `pawsh.ai`.

use crate::chat::{
    ChatConversation, ChatPersistenceError, ChatStorageMode, ChatTurn, STREAMING_REASONING_ID,
    build_context_snapshot, chat_history_path, load_chat_history_file, save_chat_history_file,
};
use crate::context_chips::{
    ContextChipKind, GIT_STATUS_TIMEOUT, GitStatusState, assemble_redacted_context,
    fetch_git_status_async,
};
use crate::i18n::AiKey;
use crate::markdown::{prepare_code_block_copy, prepare_code_block_insert};
use crate::safety::PreparedCommandAction;
use crate::service::{MultiTurnChatRequest, prepare_multi_turn_chat_payload};
use crate::state::{AiCoordinator, AiFeedback, AiInputFocus, AiMessage, AiOverlayMode};
use crate::streaming::{AiStreamPhase, StreamCancelToken, StreamingHandle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::TextEditState;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Instant;

impl AiCoordinator {
    /// Captures the latest active terminal selection through [`TerminalSessionInspector`] without
    /// blocking GPUI on unrelated renders.
    pub fn refresh_selection_snapshot(&self) {
        let sid = self.ui.read().active_context.session_id;
        let selected = sid.and_then(|s| {
            self.session_inspector
                .read()
                .as_ref()
                .and_then(|insp| insp.selected_text(s))
        });
        let cleaned = selected.filter(|s| !s.trim().is_empty());
        let mut ui = self.ui.write();
        if ui.active_selection != cleaned {
            ui.active_selection = cleaned;
        }
    }

    /// Refreshes `git status` asynchronously off the UI thread with a strict 2s timeout.
    pub fn refresh_git_status_async(self: &Arc<Self>, force: bool) {
        if !*self.active.read() {
            return;
        }
        let (is_local, cwd_opt) = {
            let ui = self.ui.read();
            (ui.active_context.is_local, ui.active_context.cwd.clone())
        };
        let Some(cwd) = cwd_opt.filter(|c| !c.trim().is_empty()) else {
            self.ui.write().git_status = GitStatusState::Idle;
            return;
        };
        if !is_local {
            self.ui.write().git_status = GitStatusState::Unavailable {
                cwd,
                reason: "remote session".to_string(),
            };
            return;
        }
        if !force {
            let ui = self.ui.read();
            let already_current = match &ui.git_status {
                GitStatusState::Loading { cwd: c } | GitStatusState::Unavailable { cwd: c, .. } => {
                    c == &cwd
                }
                GitStatusState::Ready(info) => info.cwd == cwd,
                GitStatusState::Idle => false,
            };
            if already_current {
                return;
            }
        }

        let Some(rt) = self.runtime.read().clone() else {
            return;
        };

        self.cancel_git_status_task();
        let fetch_seq = self
            .git_status_seq
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        self.ui.write().git_status = GitStatusState::Loading { cwd: cwd.clone() };
        let this = Arc::clone(self);
        let join = rt.spawn(async move {
            let outcome = fetch_git_status_async(&cwd, GIT_STATUS_TIMEOUT).await;
            if !*this.active.read() || this.git_status_seq.load(Ordering::Acquire) != fetch_seq {
                return;
            }
            {
                let mut ui = this.ui.write();
                if ui.active_context.cwd.as_deref() == Some(cwd.as_str()) {
                    ui.git_status = match outcome {
                        Ok(info) => GitStatusState::Ready(info),
                        Err(reason) => GitStatusState::Unavailable { cwd, reason },
                    };
                }
            }
            this.notify_ui();
        });
        *self.git_status_abort.lock() = Some(join.abort_handle());
    }

    pub fn cancel_git_status_task(&self) {
        self.git_status_seq.fetch_add(1, Ordering::AcqRel);
        let abort = self.git_status_abort.lock().take();
        if let Some(abort) = abort {
            abort.abort();
        }
    }

    pub fn clear_vault_key_cache(&self) {
        *self.chat_vault_key_cache.lock() = None;
    }

    /// Loads persisted chat history off the UI thread, decrypting via `LocalVaultKeyProvider` when
    /// active/unlocked and surfacing lock/decrypt/corrupt errors explicitly in the UI.
    pub fn load_chat_history_async(self: &Arc<Self>, user_initiated: bool) {
        if !*self.active.read() {
            return;
        }
        let config_root = self.config_root.read().clone();
        if config_root.as_os_str().is_empty() {
            return;
        }
        let path = chat_history_path(&config_root);
        let vault = self.vault_key_provider.read().clone();
        let epoch = vault.as_ref().map(|v| v.vault_unlock_epoch());

        let this = Arc::clone(self);
        let run = move || {
            let mut cache_guard = this.chat_vault_key_cache.lock();
            if !*this.active.read() {
                *cache_guard = None;
                return;
            }
            let result = load_chat_history_file(&path, vault.as_deref(), &mut cache_guard);
            if !*this.active.read() {
                *cache_guard = None;
                return;
            }

            let current_epoch = this
                .vault_key_provider
                .read()
                .as_ref()
                .map(|v| v.vault_unlock_epoch());
            if current_epoch != epoch {
                return;
            }
            {
                let mut ui = this.ui.write();
                if !*this.active.read() {
                    *cache_guard = None;
                    return;
                }
                ui.chat.loaded_from_disk = true;
                ui.chat.last_vault_epoch = epoch;
                match result {
                    Ok(loaded) => {
                        ui.chat.merge_loaded_conversations(loaded.conversations);
                        ui.chat.storage_mode = loaded.storage_mode;
                        ui.chat.persistence_error = None;
                        ui.chat.persistence_blocked = false;
                        if user_initiated {
                            ui.feedback = Some(AiFeedback::Success(
                                pawsh_core::global_i18n()
                                    .msg(AiKey::ChatFeedbackReloaded)
                                    .into_owned(),
                            ));
                        }
                    }
                    Err(err) => {
                        if matches!(err, ChatPersistenceError::VaultLocked) {
                            ui.chat.storage_mode = ChatStorageMode::VaultLocked;
                        }
                        ui.chat.persistence_blocked = true;
                        ui.chat.persistence_error = Some(err);
                    }
                }
            }
            drop(cache_guard);
            this.notify_ui();
        };

        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            rt.spawn_blocking(run);
        } else {
            run();
        }
    }

    /// Triggers an automatic reload if Cloud Sync's vault unlock epoch changed since the last load.
    pub fn maybe_reload_chat_on_vault_change(self: &Arc<Self>) {
        let vault_epoch = self
            .vault_key_provider
            .read()
            .as_ref()
            .map(|v| v.vault_unlock_epoch());
        let should_load = {
            let ui = self.ui.read();
            !ui.chat.loaded_from_disk
                || (ui.chat.persistence_blocked && ui.chat.last_vault_epoch != vault_epoch)
        };
        if should_load {
            self.load_chat_history_async(false);
        }
    }

    /// Persists the current conversation list atomically off the UI thread (`0o600`), encrypting
    /// at rest whenever Cloud Sync's vault is unlocked, and never overwriting locked/corrupt files.
    pub fn persist_chat_history_async(self: &Arc<Self>) {
        if !*self.active.read() {
            return;
        }
        let config_root = self.config_root.read().clone();
        if config_root.as_os_str().is_empty() {
            return;
        }
        if self.ui.read().chat.persistence_blocked {
            return;
        }
        let path = chat_history_path(&config_root);
        let this = Arc::clone(self);

        let run = move || {
            let mut cache_guard = this.chat_vault_key_cache.lock();
            if !*this.active.read() {
                *cache_guard = None;
                return;
            }
            let vault = this.vault_key_provider.read().clone();
            let epoch = vault.as_ref().map(|v| v.vault_unlock_epoch());

            // Never overwrite an existing disk file before initial load/merge completes: load and
            // merge first so locked or corrupt pre-existing history blocks persistence safely.
            let needs_initial_load = !this.ui.read().chat.loaded_from_disk && path.exists();
            if needs_initial_load {
                let load_res = load_chat_history_file(&path, vault.as_deref(), &mut cache_guard);
                if !*this.active.read() {
                    *cache_guard = None;
                    return;
                }
                match load_res {
                    Ok(loaded) => {
                        let mut ui = this.ui.write();
                        ui.chat.loaded_from_disk = true;
                        ui.chat.last_vault_epoch = epoch;
                        ui.chat.merge_loaded_conversations(loaded.conversations);
                        ui.chat.storage_mode = loaded.storage_mode;
                        ui.chat.persistence_error = None;
                        ui.chat.persistence_blocked = false;
                    }
                    Err(err) => {
                        {
                            let mut ui = this.ui.write();
                            ui.chat.loaded_from_disk = true;
                            ui.chat.last_vault_epoch = epoch;
                            if matches!(err, ChatPersistenceError::VaultLocked) {
                                ui.chat.storage_mode = ChatStorageMode::VaultLocked;
                            }
                            ui.chat.persistence_blocked = true;
                            let localized = localize_persistence_error(&err);
                            ui.chat.persistence_error = Some(err);
                            ui.feedback = Some(AiFeedback::Error(localized));
                        }
                        drop(cache_guard);
                        this.notify_ui();
                        return;
                    }
                }
            }

            // Snapshot the LATEST conversation state inside the serialized persistence lock so
            // concurrent saves can never land out of order.
            let (conversations, blocked) = {
                let ui = this.ui.read();
                (ui.chat.conversations.clone(), ui.chat.persistence_blocked)
            };
            if blocked || !*this.active.read() {
                if !*this.active.read() {
                    *cache_guard = None;
                }
                return;
            }

            let res =
                save_chat_history_file(&path, &conversations, vault.as_deref(), &mut cache_guard);
            if !*this.active.read() {
                *cache_guard = None;
                return;
            }

            match res {
                Ok(mode) => {
                    let mut ui = this.ui.write();
                    if !*this.active.read() {
                        *cache_guard = None;
                        return;
                    }
                    ui.chat.loaded_from_disk = true;
                    ui.chat.last_vault_epoch = epoch;
                    ui.chat.storage_mode = mode;
                    if !ui.chat.persistence_blocked {
                        ui.chat.persistence_error = None;
                    }
                }
                Err(err) => {
                    let mut ui = this.ui.write();
                    if !*this.active.read() {
                        *cache_guard = None;
                        return;
                    }
                    if matches!(err, ChatPersistenceError::VaultLocked) {
                        ui.chat.storage_mode = ChatStorageMode::VaultLocked;
                        ui.chat.persistence_blocked = true;
                    }
                    let localized = localize_persistence_error(&err);
                    ui.chat.persistence_error = Some(err);
                    ui.feedback = Some(AiFeedback::Error(localized));
                }
            }
            drop(cache_guard);
            this.notify_ui();
        };

        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            rt.spawn_blocking(run);
        } else {
            run();
        }
    }

    /// Handles chat, context-chip, and Markdown code-block UI messages.
    pub fn handle_chat_message(self: &Arc<Self>, msg: AiMessage) -> Option<Vec<HostAction>> {
        let actions = match msg {
            AiMessage::SetChatScope(scope_kind) => {
                if self.ui.read().chat.active_scope != scope_kind {
                    let _ = self.cancel_active_stream(true);
                    self.commit_stopped_chat_stream_if_any();
                }
                let mut ui = self.ui.write();
                ui.chat.active_scope = scope_kind;
                ui.chat.renaming_conversation_id = None;
                ui.chat.pending_delete_id = None;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SelectConversation(conv_id) => {
                let _ = self.cancel_active_stream(true);
                self.commit_stopped_chat_stream_if_any();
                self.ui.write().chat.select_conversation(&conv_id);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::NewConversation => {
                let _ = self.cancel_active_stream(true);
                self.commit_stopped_chat_stream_if_any();
                let default_title = pawsh_core::global_i18n()
                    .msg(AiKey::ChatDefaultTitle)
                    .into_owned();
                {
                    let mut ui = self.ui.write();
                    let scope = ui.chat.resolved_scope(ui.active_context.session_id);
                    ui.chat.create_conversation(scope, &default_title);
                    ui.inputs.focused = Some(AiInputFocus::ChatInput);
                    ui.feedback = Some(AiFeedback::Info(
                        pawsh_core::global_i18n()
                            .msg(AiKey::ChatFeedbackCreated)
                            .into_owned(),
                    ));
                }
                self.persist_chat_history_async();
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::StartRenameConversation => {
                let mut ui = self.ui.write();
                if let Some(conv) = ui
                    .chat
                    .active_conversation(ui.active_context.session_id)
                    .cloned()
                {
                    ui.chat.renaming_conversation_id = Some(conv.id);
                    ui.chat.pending_delete_id = None;
                    ui.inputs.chat_rename = TextEditState::new(conv.title);
                    ui.inputs.focused = Some(AiInputFocus::ChatRename);
                }
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ConfirmRenameConversation => {
                let renamed = {
                    let mut ui = self.ui.write();
                    let Some(id) = ui.chat.renaming_conversation_id.clone() else {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    };
                    let title = ui.inputs.chat_rename.text().to_string();
                    if ui.chat.rename_conversation(&id, &title).is_ok() {
                        ui.inputs.chat_rename = TextEditState::default();
                        ui.inputs.focused = Some(AiInputFocus::ChatInput);
                        ui.feedback = Some(AiFeedback::Success(
                            pawsh_core::global_i18n()
                                .msg(AiKey::ChatFeedbackRenamed)
                                .into_owned(),
                        ));
                        true
                    } else {
                        ui.feedback = Some(AiFeedback::Error(
                            pawsh_core::global_i18n()
                                .msg(AiKey::ChatErrorEmptyTitle)
                                .into_owned(),
                        ));
                        false
                    }
                };
                if renamed {
                    self.persist_chat_history_async();
                }
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::CancelRenameConversation => {
                let mut ui = self.ui.write();
                ui.chat.renaming_conversation_id = None;
                ui.inputs.chat_rename = TextEditState::default();
                ui.inputs.focused = Some(AiInputFocus::ChatInput);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ArmDeleteConversation(conv_id) => {
                let mut ui = self.ui.write();
                ui.chat.pending_delete_id = Some(conv_id);
                ui.chat.renaming_conversation_id = None;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::CancelDeleteConversation => {
                self.ui.write().chat.pending_delete_id = None;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ConfirmDeleteConversation(conv_id) => {
                let deleting_streaming = self.ui.read().chat.streaming_conversation_id.as_deref()
                    == Some(conv_id.as_str());
                if deleting_streaming {
                    let _ = self.cancel_active_stream(false);
                }
                let deleted = {
                    let mut ui = self.ui.write();
                    if ui.chat.delete_conversation(&conv_id).is_some() {
                        ui.feedback = Some(AiFeedback::Info(
                            pawsh_core::global_i18n()
                                .msg(AiKey::ChatFeedbackDeleted)
                                .into_owned(),
                        ));
                        true
                    } else {
                        false
                    }
                };
                if deleted {
                    self.persist_chat_history_async();
                }
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ReloadChatHistory => {
                self.load_chat_history_async(true);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::ToggleContextChip(kind) => {
                if kind == ContextChipKind::Selection {
                    self.refresh_selection_snapshot();
                } else if kind == ContextChipKind::GitStatus {
                    self.refresh_git_status_async(false);
                }
                self.ui.write().context_chips.toggle(kind);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::RefreshContextChips => {
                self.refresh_selection_snapshot();
                self.refresh_git_status_async(true);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::SubmitChat => self.submit_chat_async(),
            AiMessage::ToggleChatMessageReasoning(msg_id) => {
                self.ui.write().chat.toggle_reasoning_expanded(&msg_id);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::InsertChatCodeBlock(raw_code) => self.insert_chat_code_block(&raw_code),
            AiMessage::CopyChatCodeBlock(raw_code) => self.copy_chat_code_block(&raw_code),
            _ => return None,
        };
        Some(actions)
    }

    /// Submits a multi-turn chat message through P3.1's real-time streaming pipeline with
    /// P1.5 secret redaction, attached context chips, per-message `<think>` separation, and
    /// atomic off-thread conversation persistence.
    pub fn submit_chat_async(self: &Arc<Self>) -> Vec<HostAction> {
        let raw_input = self.ui.read().inputs.chat_input.text().trim().to_string();
        if raw_input.is_empty() {
            self.ui.write().feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ChatErrorEmptyMessage)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        }

        self.refresh_selection_snapshot();
        let _ = self.cancel_active_stream(true);
        self.commit_stopped_chat_stream_if_any();
        let request_id = self.allocate_request_id();
        let default_title = pawsh_core::global_i18n()
            .msg(AiKey::ChatDefaultTitle)
            .into_owned();

        let (
            conv_id,
            req,
            chip_redacted_count,
            chip_categories,
            dispatched_provider,
            dispatched_model,
        ) = {
            let cfg = self.config.read();
            let dispatched_provider = cfg.provider;
            let dispatched_model = cfg.active_profile().model;
            let mut ui = self.ui.write();

            let scope = ui.chat.resolved_scope(ui.active_context.session_id);
            let conv_id = ui.chat.ensure_active_conversation(scope, &default_title);
            let history = ui
                .chat
                .conversation_by_id(&conv_id)
                .map_or_default(ChatConversation::to_provider_history);

            let snapshot = build_context_snapshot(&ui);
            let assembled = assemble_redacted_context(&cfg, &ui.context_chips, &snapshot);
            let chip_redacted_count = assembled.redacted_count;
            let chip_categories = assembled.categories.clone();
            let attached_chip_labels: Vec<String> = assembled
                .chips
                .iter()
                .map(|c| {
                    pawsh_core::global_i18n()
                        .msg(c.kind.label_key())
                        .into_owned()
                })
                .collect();

            let req = MultiTurnChatRequest {
                history,
                user_message: raw_input,
                attached_context: (!assembled.combined_prompt.is_empty())
                    .then_some(assembled.combined_prompt),
                shell: ui.active_context.shell.clone(),
                os: ui.active_context.os,
                cwd: ui.active_context.cwd.clone(),
                env_tier: ui.active_context.env_tier,
            };

            let prepared = match prepare_multi_turn_chat_payload(&cfg, &req) {
                Ok(p) => p,
                Err(err) => {
                    ui.feedback = Some(AiFeedback::Error(err.to_string()));
                    return vec![HostAction::NotifyPluginUi];
                }
            };

            let mut preview = prepared.preview_payload.clone();
            preview.redacted_count = preview.redacted_count.saturating_add(chip_redacted_count);
            for (&cat, &cnt) in &chip_categories {
                *preview.categories.entry(cat).or_insert(0) += cnt;
            }
            ui.last_sent_payload = Some(preview);

            // Persist ONLY the P1.5-redacted user turn & redacted context into the conversation!
            if let Some(conv) = ui.chat.conversation_by_id_mut(&conv_id) {
                conv.push_turn(ChatTurn::user(
                    prepared.redacted_user_message,
                    prepared.redacted_context,
                    attached_chip_labels,
                ));
            }

            ui.inputs.chat_input = TextEditState::default();
            ui.active_request_id = request_id;
            ui.busy = true;
            ui.chat.streaming_conversation_id = Some(conv_id.clone());
            ui.chat.streaming_dispatched = Some((dispatched_provider, dispatched_model.clone()));
            ui.chat
                .expanded_reasoning_ids
                .remove(STREAMING_REASONING_ID);
            ui.stream.reset_for_stream(AiOverlayMode::Chat);
            ui.feedback = None;
            (
                conv_id,
                req,
                chip_redacted_count,
                chip_categories,
                dispatched_provider,
                dispatched_model,
            )
        };

        self.persist_chat_history_async();

        let Some(rt) = self.runtime.read().clone() else {
            let mut ui = self.ui.write();
            ui.busy = false;
            ui.chat.streaming_conversation_id = None;
            ui.chat.streaming_dispatched = None;
            ui.stream.phase = AiStreamPhase::Idle;
            ui.feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };

        let cancel = StreamCancelToken::new();
        let cancel_task = cancel.clone();
        let this = Arc::clone(self);
        let mut handle_slot = self.active_stream.lock();
        let join = rt.spawn(async move {
            let mut last_notify: Option<Instant> = None;
            let res = this
                .service
                .chat_streaming(req, &cancel_task, |ev| {
                    this.apply_stream_event(request_id, ev, &mut last_notify);
                })
                .await;
            this.clear_stream_handle_if_matching(request_id);
            let model_prices = this.config.read().model_prices.clone();

            let should_persist = {
                let mut ui = this.ui.write();
                if ui.active_request_id != request_id {
                    return;
                }
                ui.busy = false;
                ui.stream.is_thinking_active = false;
                ui.stream.retry_status = None;
                ui.chat.streaming_conversation_id = None;
                ui.chat.streaming_dispatched = None;

                match res {
                    Ok((completion, prepared)) => {
                        if let Some(u) = completion.usage.as_ref()
                            && !u.is_empty()
                        {
                            let _ = ui.session_usage.record(
                                dispatched_provider,
                                &dispatched_model,
                                u,
                                &model_prices,
                            );
                        }
                        let mut final_preview = prepared.preview_payload;
                        final_preview.redacted_count = final_preview
                            .redacted_count
                            .saturating_add(chip_redacted_count);
                        for (cat, cnt) in chip_categories {
                            *final_preview.categories.entry(cat).or_insert(0) += cnt;
                        }
                        ui.last_sent_payload = Some(final_preview);
                        ui.stream.visible_text.clone_from(&completion.text);
                        ui.stream.reasoning_text.clone_from(&completion.reasoning);
                        ui.stream.usage.clone_from(&completion.usage);
                        ui.stream
                            .finish_reason
                            .clone_from(&completion.finish_reason);
                        ui.stream.phase = if completion.cancelled {
                            AiStreamPhase::Stopped
                        } else {
                            AiStreamPhase::Completed
                        };

                        let has_content = !completion.text.trim().is_empty()
                            || !completion.reasoning.trim().is_empty();
                        let was_expanded = ui.chat.is_reasoning_expanded(STREAMING_REASONING_ID);
                        if has_content {
                            let turn = ChatTurn::assistant(
                                completion.text,
                                Some(completion.reasoning),
                                completion.cancelled,
                                completion.usage,
                            );
                            let turn_id = turn.id.clone();
                            let pushed =
                                if let Some(conv) = ui.chat.conversation_by_id_mut(&conv_id) {
                                    conv.push_turn(turn);
                                    true
                                } else {
                                    false
                                };
                            if pushed {
                                if was_expanded {
                                    ui.chat.expanded_reasoning_ids.insert(turn_id);
                                }
                                ui.stream = crate::streaming::AiStreamViewState::default();
                                true
                            } else {
                                false
                            }
                        } else {
                            false
                        }
                    }
                    Err(err) => {
                        let partial_vis = ui.stream.visible_text.clone();
                        let partial_reason = ui.stream.reasoning_text.clone();
                        let partial_usage = ui.stream.usage.clone();
                        if let Some(u) = partial_usage.as_ref()
                            && !u.is_empty()
                        {
                            let _ = ui.session_usage.record(
                                dispatched_provider,
                                &dispatched_model,
                                u,
                                &model_prices,
                            );
                        }
                        let mut persisted_partial = false;
                        if (!partial_vis.trim().is_empty() || !partial_reason.trim().is_empty())
                            && let Some(conv) = ui.chat.conversation_by_id_mut(&conv_id)
                        {
                            conv.push_turn(ChatTurn::assistant(
                                partial_vis,
                                Some(partial_reason),
                                true,
                                partial_usage,
                            ));
                            ui.stream = crate::streaming::AiStreamViewState::default();
                            persisted_partial = true;
                        } else {
                            ui.stream.phase = AiStreamPhase::Idle;
                        }
                        ui.feedback = Some(AiFeedback::Error(err.to_string()));
                        persisted_partial
                    }
                }
            };
            if should_persist {
                this.persist_chat_history_async();
            }
            this.pending_stream_flush.store(false, Ordering::Release);
            this.notify_ui();
        });
        *handle_slot = Some(StreamingHandle::new(
            request_id,
            cancel,
            Some(join.abort_handle()),
        ));
        drop(handle_slot);
        vec![HostAction::NotifyPluginUi]
    }

    /// Commits any partial streamed assistant reply into the active chat conversation when the
    /// user stops a running chat stream (Stop button / Esc / mode switch / drawer close).
    pub fn commit_stopped_chat_stream_if_any(self: &Arc<Self>) {
        let model_prices = self.config.read().model_prices.clone();
        let committed = {
            let mut ui = self.ui.write();
            let Some(conv_id) = ui.chat.streaming_conversation_id.take() else {
                ui.chat.streaming_dispatched = None;
                return;
            };
            let dispatched = ui.chat.streaming_dispatched.take();
            let partial_vis = std::mem::take(&mut ui.stream.visible_text);
            let partial_reason = std::mem::take(&mut ui.stream.reasoning_text);
            let usage = ui.stream.usage.take();
            if let Some((provider, model)) = dispatched
                && let Some(u) = usage.as_ref()
                && !u.is_empty()
            {
                let _ = ui.session_usage.record(provider, &model, u, &model_prices);
            }
            if partial_vis.trim().is_empty() && partial_reason.trim().is_empty() {
                ui.stream = crate::streaming::AiStreamViewState::default();
                return;
            }
            let was_expanded = ui.chat.is_reasoning_expanded(STREAMING_REASONING_ID);
            let turn = ChatTurn::assistant(partial_vis, Some(partial_reason), true, usage);
            let turn_id = turn.id.clone();
            let pushed = if let Some(conv) = ui.chat.conversation_by_id_mut(&conv_id) {
                conv.push_turn(turn);
                true
            } else {
                false
            };
            if pushed {
                if was_expanded {
                    ui.chat.expanded_reasoning_ids.insert(turn_id);
                }
                ui.stream = crate::streaming::AiStreamViewState::default();
                true
            } else {
                false
            }
        };
        if committed {
            self.persist_chat_history_async();
        }
    }

    /// Safely inserts a Markdown code block into the active terminal prompt (**NEVER auto-runs!**).
    pub fn insert_chat_code_block(&self, raw_code: &str) -> Vec<HostAction> {
        let mut ui = self.ui.write();
        let env_tier = ui.active_context.env_tier;
        let elevated_confirmed = ui.elevated_confirmed;
        let sid = ui.active_context.session_id;
        let pane_id = ui.active_context.pane_id;

        match prepare_code_block_insert(raw_code, env_tier, elevated_confirmed) {
            Ok((prepared @ PreparedCommandAction::InsertBytes(_), _)) => {
                let Some(host_action) = prepared.into_host_action(sid) else {
                    ui.feedback = Some(AiFeedback::Error(
                        pawsh_core::global_i18n()
                            .msg(AiKey::FeedbackNoActiveSession)
                            .into_owned(),
                    ));
                    return vec![HostAction::NotifyPluginUi];
                };
                ui.inputs.focused = None;
                ui.feedback = Some(AiFeedback::Success(
                    pawsh_core::global_i18n()
                        .msg(AiKey::MarkdownCodeInserted)
                        .into_owned(),
                ));
                let mut actions = vec![host_action];
                if let Some(pid) = pane_id {
                    actions.push(HostAction::FocusPane(pid));
                }
                actions.push(HostAction::NotifyPluginUi);
                actions
            }
            Ok(_) => vec![HostAction::NotifyPluginUi],
            Err(violation) => {
                ui.feedback = Some(AiFeedback::Error(violation.to_string()));
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    /// Copies a Markdown code block (stripped of `<think>` reasoning) to the OS clipboard.
    pub fn copy_chat_code_block(&self, raw_code: &str) -> Vec<HostAction> {
        let cleaned = prepare_code_block_copy(raw_code);
        if cleaned.trim().is_empty() {
            return vec![HostAction::NotifyPluginUi];
        }
        self.ui.write().feedback = Some(AiFeedback::Success(
            pawsh_core::global_i18n()
                .msg(AiKey::MarkdownCodeCopied)
                .into_owned(),
        ));
        vec![
            HostAction::WriteClipboard(cleaned),
            HostAction::NotifyPluginUi,
        ]
    }
}

pub(crate) fn localize_persistence_error(err: &ChatPersistenceError) -> String {
    let i18n = pawsh_core::global_i18n();
    match err {
        ChatPersistenceError::VaultLocked => i18n.msg(AiKey::ChatVaultLockedBody).into_owned(),
        ChatPersistenceError::DecryptFailed(detail) => {
            i18n.fmt(AiKey::chat_error_decrypt_failed(detail))
        }
        ChatPersistenceError::CorruptFile(detail) => {
            i18n.fmt(AiKey::chat_error_corrupt_file(detail))
        }
        ChatPersistenceError::Io(detail) => i18n.fmt(AiKey::chat_error_io(detail)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chat::{ChatScope, ChatScopeKind, ChatTurn};
    use crate::config::{AiConfig, AiProviderKind, EnvironmentTier};
    use crate::credentials::AiCredentialVault;
    use crate::overlay::AiOverlaySnapshot;
    use crate::providers::ChatRole;
    use crate::service::AiAssistantService;
    use crate::{AiPlugin, AiUiPlugin, PLUGIN_ID};
    use parking_lot::RwLock;
    use pawsh_core::{PluginId, SessionId};
    use pawsh_plugin_api::{
        HostAction, HostEvent, LocalVaultKeyProvider, PawshPlugin, PluginDeactivateContext,
        SessionCwdUpdate,
    };
    use pawsh_ssh::credentials::InMemoryCredentialStore;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use zeroize::Zeroizing;

    struct DummyVault {
        unlocked: AtomicBool,
        epoch: AtomicU64,
        derive_delay_ms: u64,
    }

    impl LocalVaultKeyProvider for DummyVault {
        fn is_vault_unlocked(&self) -> bool {
            self.unlocked.load(Ordering::Acquire)
        }

        fn vault_unlock_epoch(&self) -> u64 {
            self.epoch.load(Ordering::Acquire)
        }

        fn derive_local_key(&self, domain: &str, salt: &[u8]) -> Option<Zeroizing<[u8; 32]>> {
            if !self.is_vault_unlocked() {
                return None;
            }
            if self.derive_delay_ms > 0 {
                std::thread::sleep(Duration::from_millis(self.derive_delay_ms));
            }
            let mut key = Zeroizing::new([0u8; 32]);
            for (idx, b) in domain.bytes().chain(salt.iter().copied()).enumerate() {
                let offset = u8::try_from(idx % 256).unwrap_or(0);
                key[idx % 32] ^= b.wrapping_add(offset);
            }
            Some(key)
        }
    }

    fn make_test_harness(
        cfg: AiConfig,
        root: PathBuf,
        vault: Option<Arc<dyn LocalVaultKeyProvider>>,
    ) -> (Arc<AiCoordinator>, AiPlugin, AiUiPlugin) {
        let store = Arc::new(InMemoryCredentialStore::new());
        let active = Arc::new(RwLock::new(true));
        let config = Arc::new(RwLock::new(cfg));
        let service = Arc::new(AiAssistantService::new(
            Arc::clone(&active),
            Arc::clone(&config),
            AiCredentialVault::with_store(store),
        ));
        let coordinator = Arc::new(AiCoordinator::new(Arc::clone(&service), active, config));
        coordinator.set_config_root(root);
        *coordinator.vault_key_provider.write() = vault;
        let domain_plugin = AiPlugin {
            coordinator: Arc::clone(&coordinator),
            service,
        };
        let ui_plugin = AiUiPlugin::new(Arc::clone(&coordinator));
        (coordinator, domain_plugin, ui_plugin)
    }

    #[test]
    fn persist_before_initial_load_refuses_to_overwrite_locked_or_corrupt_disk_file() {
        let tmp_root = std::env::temp_dir().join(format!(
            "pawsh-ai-chat-guard-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp_root).expect("create temp root");
        let path = chat_history_path(&tmp_root);

        // 1. Pre-populate an encrypted chat file on disk while vault is unlocked.
        let vault = Arc::new(DummyVault {
            unlocked: AtomicBool::new(true),
            epoch: AtomicU64::new(1),
            derive_delay_ms: 0,
        });
        let mut orig_conv = ChatConversation::new("Secret History", ChatScope::Workspace);
        orig_conv.push_turn(ChatTurn::user(
            "preserved prompt".to_string(),
            None,
            Vec::new(),
        ));
        let mut cache = None;
        save_chat_history_file(&path, &[orig_conv], Some(vault.as_ref()), &mut cache)
            .expect("seed encrypted chat file");
        let original_bytes = std::fs::read(&path).expect("read seeded bytes");

        // 2. Lock the vault and spin up a fresh coordinator whose `loaded_from_disk` is false.
        vault.unlocked.store(false, Ordering::Release);
        vault.epoch.fetch_add(1, Ordering::AcqRel);
        let (coord, _domain, ui_plugin) = make_test_harness(
            AiConfig::default(),
            tmp_root.clone(),
            Some(Arc::clone(&vault) as Arc<dyn LocalVaultKeyProvider>),
        );
        assert!(!coord.ui.read().chat.loaded_from_disk);

        // Creating a new conversation triggers `persist_chat_history_async` synchronously (no rt).
        let _ = ui_plugin.process_message(AiMessage::NewConversation);
        {
            let ui = coord.ui.read();
            assert!(ui.chat.persistence_blocked);
            assert_eq!(
                ui.chat.persistence_error,
                Some(ChatPersistenceError::VaultLocked)
            );
            assert_eq!(ui.chat.storage_mode, ChatStorageMode::VaultLocked);
        }
        assert_eq!(
            std::fs::read(&path).expect("disk bytes after locked persist"),
            original_bytes,
            "locked encrypted history on disk must NEVER be overwritten before load"
        );

        // 3. Corrupt file on disk must also block persistence and stay untouched.
        let corrupt_bytes = b"{not valid chat json!!!".to_vec();
        std::fs::write(&path, &corrupt_bytes).expect("write corrupt file");
        let (coord2, _domain2, ui_plugin2) =
            make_test_harness(AiConfig::default(), tmp_root.clone(), None);
        let _ = ui_plugin2.process_message(AiMessage::NewConversation);
        {
            let ui = coord2.ui.read();
            assert!(ui.chat.persistence_blocked);
            assert!(matches!(
                ui.chat.persistence_error,
                Some(ChatPersistenceError::CorruptFile(_))
            ));
        }
        assert_eq!(
            std::fs::read(&path).expect("disk bytes after corrupt persist"),
            corrupt_bytes,
            "corrupt file on disk must NEVER be overwritten before load"
        );

        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test]
    async fn deactivate_during_concurrent_persistence_clears_vault_key_cache_deterministically() {
        for iter in 0..5 {
            let tmp_root = std::env::temp_dir().join(format!(
                "pawsh-ai-chat-deact-{}-{}-{}",
                std::process::id(),
                iter,
                uuid::Uuid::new_v4()
            ));
            std::fs::create_dir_all(&tmp_root).expect("create temp root");
            let vault = Arc::new(DummyVault {
                unlocked: AtomicBool::new(true),
                epoch: AtomicU64::new(1),
                derive_delay_ms: 15,
            });
            let (coord, mut domain, ui_plugin) = make_test_harness(
                AiConfig::default(),
                tmp_root.clone(),
                Some(Arc::clone(&vault) as Arc<dyn LocalVaultKeyProvider>),
            );
            *coord.runtime.write() = Some(tokio::runtime::Handle::current());

            // Queue multiple concurrent background loads and saves right before deactivation.
            let _ = ui_plugin.process_message(AiMessage::NewConversation);
            coord.persist_chat_history_async();
            coord.load_chat_history_async(false);
            coord.persist_chat_history_async();
            tokio::time::sleep(Duration::from_millis(5)).await;

            let mut ctx = PluginDeactivateContext {
                plugin_id: PluginId::from(PLUGIN_ID),
            };
            domain.deactivate(&mut ctx).expect("deactivate");

            // Give any remaining queued blocking tasks time to run after deactivate.
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert!(
                coord.chat_vault_key_cache.lock().is_none(),
                "iteration {iter}: vault key cache must remain cleared after deactivate"
            );
            assert!(
                coord.ui.read().chat.conversations.is_empty(),
                "iteration {iter}: conversations must stay empty after deactivate"
            );
            let _ = std::fs::remove_dir_all(&tmp_root);
        }
    }

    #[tokio::test]
    async fn stream_lifecycle_empty_submit_scope_switch_and_delete_isolation() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let addr = listener.local_addr().expect("local addr");
        let server = tokio::spawn(async move {
            for idx in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let chunk = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {{\"choices\":[{{\"delta\":{{\"content\":\"partial stream {idx}\"}}}}]}}\n\n"
                );
                let _ = sock.write_all(chunk.as_bytes()).await;
                let _ = sock.flush().await;
                tokio::time::sleep(Duration::from_secs(10)).await;
            }
        });

        let tmp_root = std::env::temp_dir().join(format!(
            "pawsh-ai-chat-life-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&tmp_root).expect("create temp root");
        let mut cfg = AiConfig {
            provider: AiProviderKind::OpenAiCompatible,
            ..AiConfig::default()
        };
        cfg.profile_mut(AiProviderKind::OpenAiCompatible).base_url = format!("http://{addr}/v1");

        let (coord, _domain, ui_plugin) = make_test_harness(cfg, tmp_root.clone(), None);
        *coord.runtime.write() = Some(tokio::runtime::Handle::current());
        let sid = SessionId::new();
        {
            let mut ui = coord.ui.write();
            ui.active_context.session_id = Some(sid);
            ui.active_context.env_tier = EnvironmentTier::Local;
            ui.chat.active_scope = ChatScopeKind::Session;
            ui.chat.loaded_from_disk = true;
        }
        let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::Chat));

        // 1. Start Turn 1 in Session scope and wait until partial stream arrives.
        coord
            .ui
            .write()
            .inputs
            .chat_input
            .set_text("stream one".to_string());
        let _ = ui_plugin.process_message(AiMessage::SubmitChat);
        for _ in 0..80 {
            if coord
                .ui
                .read()
                .stream
                .visible_text
                .contains("partial stream 0")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(coord.has_active_stream_handle());
        let conv_a_id = coord
            .ui
            .read()
            .chat
            .active_conversation(Some(sid))
            .expect("conv A")
            .id
            .clone();
        let snap_streaming = {
            let cfg_guard = coord.config.read();
            let ui_guard = coord.ui.read();
            AiOverlaySnapshot::capture(&cfg_guard, &ui_guard)
        };
        assert_eq!(
            snap_streaming.chat.streaming_conversation_id.as_deref(),
            Some(conv_a_id.as_str())
        );

        // 2. Empty SubmitChat MUST NOT cancel the running stream!
        coord
            .ui
            .write()
            .inputs
            .chat_input
            .set_text("   ".to_string());
        let _ = ui_plugin.process_message(AiMessage::SubmitChat);
        assert!(
            coord.has_active_stream_handle(),
            "empty submit must not cancel an active stream"
        );
        assert!(coord.ui.read().busy);

        // 3. Switching scope cancels stream and commits partial turn into Conv A only.
        let _ = ui_plugin.process_message(AiMessage::SetChatScope(ChatScopeKind::Workspace));
        assert!(!coord.has_active_stream_handle());
        assert!(!coord.ui.read().busy);
        assert!(coord.ui.read().chat.streaming_conversation_id.is_none());
        {
            let ui = coord.ui.read();
            let conv_a = ui.chat.conversation_by_id(&conv_a_id).expect("conv A");
            let last = conv_a.messages.last().expect("committed partial turn");
            assert_eq!(last.role, ChatRole::Assistant);
            assert!(last.stopped);
            assert_eq!(last.content, "partial stream 0");
            assert!(ui.chat.active_conversation(Some(sid)).is_none());
        }

        // 4. Start Turn 2 in Workspace scope, then delete that conversation while streaming.
        coord
            .ui
            .write()
            .inputs
            .chat_input
            .set_text("stream two".to_string());
        let _ = ui_plugin.process_message(AiMessage::SubmitChat);
        for _ in 0..80 {
            if coord
                .ui
                .read()
                .stream
                .visible_text
                .contains("partial stream 1")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        assert!(coord.has_active_stream_handle());
        let conv_b_id = coord
            .ui
            .read()
            .chat
            .active_conversation(Some(sid))
            .expect("conv B")
            .id
            .clone();

        let _ = ui_plugin.process_message(AiMessage::ConfirmDeleteConversation(conv_b_id.clone()));
        assert!(!coord.has_active_stream_handle());
        assert!(!coord.ui.read().busy);
        assert!(
            coord
                .ui
                .read()
                .chat
                .conversation_by_id(&conv_b_id)
                .is_none()
        );

        server.abort();
        let _ = std::fs::remove_dir_all(&tmp_root);
    }

    #[tokio::test]
    async fn cwd_events_update_active_context_notify_ui_and_refresh_git_status() {
        let tmp_root = std::env::temp_dir().join(format!(
            "pawsh-ai-chat-cwd-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        let repo_dir = tmp_root.join("repo");
        let plain_dir = tmp_root.join("plain");
        std::fs::create_dir_all(&repo_dir).expect("create repo dir");
        std::fs::create_dir_all(&plain_dir).expect("create plain dir");

        let init_status = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&repo_dir)
            .status()
            .expect("run git init");
        assert!(init_status.success());
        std::fs::write(repo_dir.join("README.md"), "hello\n").expect("seed untracked file");

        let (coord, mut domain, ui_plugin) =
            make_test_harness(AiConfig::default(), tmp_root.clone(), None);
        *coord.runtime.write() = Some(tokio::runtime::Handle::current());
        let active_sid = SessionId::new();
        let other_sid = SessionId::new();
        {
            let mut ui = coord.ui.write();
            ui.active_context.session_id = Some(active_sid);
            ui.active_context.is_local = true;
            ui.active_context.cwd = Some(plain_dir.to_string_lossy().into_owned());
        }
        let _ = ui_plugin.process_message(AiMessage::OpenDrawer(AiOverlayMode::Chat));
        // Wait for OpenDrawer's initial async git-status probe on `plain_dir` to settle and drain
        // its pending UI notification so it cannot race into step 1's `domain.on_host_event` call.
        for _ in 0..80 {
            if !matches!(coord.ui.read().git_status, GitStatusState::Loading { .. }) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let _ = coord.drain_pending_actions();

        // 1. CwdChanged for an inactive session must NOT overwrite active_context.cwd.
        let other_actions = domain.on_host_event(&HostEvent::CwdChanged {
            session_id: other_sid,
            cwd: "/tmp/other".to_string(),
        });
        assert!(
            !other_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(
            coord.ui.read().active_context.cwd.as_deref(),
            Some(plain_dir.to_string_lossy().as_ref())
        );

        // 2. CwdChanged for the active session updates CWD, notifies UI, and refreshes Git status.
        let repo_str = repo_dir.to_string_lossy().into_owned();
        let active_actions = domain.on_host_event(&HostEvent::CwdChanged {
            session_id: active_sid,
            cwd: repo_str.clone(),
        });
        assert!(
            active_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(
            coord.ui.read().active_context.cwd.as_deref(),
            Some(repo_str.as_str())
        );
        for _ in 0..80 {
            if matches!(coord.ui.read().git_status, GitStatusState::Ready(_)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        match &coord.ui.read().git_status {
            GitStatusState::Ready(info) => {
                assert_eq!(info.cwd, repo_str);
                assert_eq!(info.untracked, 1);
            }
            other => panic!("expected Ready git status for repo dir, got {other:?}"),
        }

        // 3. SessionCwdUpdated for active session updates CWD, notifies UI, and refreshes status.
        let plain_str = plain_dir.to_string_lossy().into_owned();
        let upd_actions = domain.on_host_event(&HostEvent::SessionCwdUpdated(SessionCwdUpdate {
            session_id: active_sid,
            pane_id: None,
            cwd: plain_str.clone(),
            hostname: None,
            raw_uri: None,
        }));
        assert!(
            upd_actions
                .iter()
                .any(|a| matches!(a, HostAction::NotifyPluginUi))
        );
        assert_eq!(
            coord.ui.read().active_context.cwd.as_deref(),
            Some(plain_str.as_str())
        );
        for _ in 0..80 {
            if matches!(
                coord.ui.read().git_status,
                GitStatusState::Unavailable { ref cwd, .. } if cwd == &plain_str
            ) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(matches!(
            coord.ui.read().git_status,
            GitStatusState::Unavailable { ref cwd, .. } if cwd == &plain_str
        ));

        let _ = std::fs::remove_dir_all(&tmp_root);
    }
}
