//! Preferences MCP server CRUD state, OS Keychain auth secret management, and off-UI-thread
//! "Test / Refresh Tools" discovery operations on [`AiCoordinator`].

use crate::PLUGIN_ID;
use crate::agent::AiAgentKey;
use crate::i18n::AiKey;
use crate::mcp::{
    DEFAULT_MCP_TIMEOUT_SECS, MAX_MCP_SERVERS, MIN_MCP_TIMEOUT_SECS, McpClientManager,
    McpServerConfig, McpToolDescriptor, McpToolPolicy, McpTransportKind, format_env_pairs,
    parse_env_pairs, split_shell_args,
};
use crate::state::{AiCoordinator, AiFeedback, AiInputFocus, AiMessage};
use crate::streaming::{StreamCancelToken, StreamingHandle};
use pawsh_plugin_api::HostAction;
use pawsh_ui::TextEditState;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;
use zeroize::Zeroizing;

/// Transient UI state for the Preferences -> AI -> MCP Servers section.
#[derive(Clone, Debug)]
pub struct McpSettingsUiState {
    pub editing_server_id: Option<String>,
    pub editor_transport: McpTransportKind,
    pub editor_use_bearer: bool,
    pub editor_timeout_secs: u64,
    pub discovered_tools: HashMap<String, Vec<McpToolDescriptor>>,
    pub testing_servers: HashSet<String>,
    pub server_errors: HashMap<String, String>,
    pub server_has_auth_secret: HashMap<String, bool>,
}

impl Default for McpSettingsUiState {
    fn default() -> Self {
        Self {
            editing_server_id: None,
            editor_transport: McpTransportKind::Stdio,
            editor_use_bearer: true,
            editor_timeout_secs: DEFAULT_MCP_TIMEOUT_SECS,
            discovered_tools: HashMap::new(),
            testing_servers: HashSet::new(),
            server_errors: HashMap::new(),
            server_has_auth_secret: HashMap::new(),
        }
    }
}

impl McpSettingsUiState {
    pub fn reset_editor(&mut self) {
        self.editing_server_id = None;
        self.editor_transport = McpTransportKind::Stdio;
        self.editor_use_bearer = true;
        self.editor_timeout_secs = DEFAULT_MCP_TIMEOUT_SECS;
    }

    pub fn load_server_into_editor(&mut self, server: &McpServerConfig) {
        self.editing_server_id = Some(server.id.clone());
        self.editor_transport = server.transport;
        self.editor_use_bearer = server.auth_use_bearer_prefix;
        self.editor_timeout_secs = server.timeout_secs;
    }

    pub fn clear_runtime_state(&mut self) {
        self.reset_editor();
        self.discovered_tools.clear();
        self.testing_servers.clear();
        self.server_errors.clear();
        self.server_has_auth_secret.clear();
    }
}

impl AiCoordinator {
    /// Cancels all in-flight MCP "Test / Refresh Tools" background probes.
    pub fn cancel_all_mcp_probes(&self) {
        let probes: Vec<StreamingHandle> = {
            let mut guard = self.active_mcp_probes.lock();
            guard.drain().map(|(_, h)| h).collect()
        };
        for handle in probes {
            handle.cancel();
        }
        self.ui.write().mcp_ui.testing_servers.clear();
    }

    /// Queries OS Keychain metadata (`has_mcp_auth_secret`) for all configured HTTP MCP servers.
    pub fn refresh_mcp_auth_statuses_async(self: &Arc<Self>) {
        if !*self.active.read() {
            return;
        }
        let Some(rt) = self.runtime.read().clone() else {
            return;
        };
        let http_ids: Vec<String> = self
            .config
            .read()
            .mcp_servers
            .iter()
            .filter(|s| s.transport == McpTransportKind::StreamableHttp)
            .map(|s| s.id.clone())
            .collect();
        if http_ids.is_empty() {
            return;
        }
        let this = Arc::clone(self);
        rt.spawn(async move {
            let mut statuses = Vec::with_capacity(http_ids.len());
            for id in http_ids {
                let has = this.service.has_mcp_auth_secret(&id).await.unwrap_or(false);
                statuses.push((id, has));
            }
            if !*this.active.read() {
                return;
            }
            {
                let mut ui = this.ui.write();
                for (id, has) in statuses {
                    ui.mcp_ui.server_has_auth_secret.insert(id, has);
                }
            }
            this.notify_ui();
        });
    }

    /// Handles all Preferences MCP server management messages.
    pub fn handle_mcp_message(self: &Arc<Self>, msg: AiMessage) -> Option<Vec<HostAction>> {
        let actions = match msg {
            AiMessage::McpSetEditorTransport(kind) => {
                let mut ui = self.ui.write();
                ui.mcp_ui.editor_transport = kind;
                ui.inputs.mcp_error = None;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::McpToggleEditorBearer => {
                let mut ui = self.ui.write();
                ui.mcp_ui.editor_use_bearer = !ui.mcp_ui.editor_use_bearer;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::McpStepEditorTimeout(delta) => {
                let mut ui = self.ui.write();
                let next = if delta < 0 {
                    ui.mcp_ui
                        .editor_timeout_secs
                        .saturating_sub(u64::from(delta.unsigned_abs()))
                } else {
                    ui.mcp_ui
                        .editor_timeout_secs
                        .saturating_add(u64::from(delta.unsigned_abs()))
                };
                ui.mcp_ui.editor_timeout_secs = next.clamp(MIN_MCP_TIMEOUT_SECS, 180);
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::McpToggleRevealAuthToken => {
                let mut ui = self.ui.write();
                ui.inputs.mcp_reveal_auth_token = !ui.inputs.mcp_reveal_auth_token;
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::McpSaveServer => self.save_mcp_server_from_editor(),
            AiMessage::McpEditServer(server_id) => self.begin_edit_mcp_server(&server_id),
            AiMessage::McpCancelEditServer => {
                let mut ui = self.ui.write();
                ui.mcp_ui.reset_editor();
                ui.inputs.clear_mcp_editor_inputs();
                vec![HostAction::NotifyPluginUi]
            }
            AiMessage::McpDeleteServer(server_id) => self.delete_mcp_server(&server_id),
            AiMessage::McpToggleServerEnabled(server_id) => {
                self.toggle_mcp_server_enabled(&server_id)
            }
            AiMessage::McpRefreshServerTools(server_id) => {
                self.refresh_mcp_server_tools_async(&server_id)
            }
            AiMessage::McpClearServerAuthSecret(server_id) => {
                self.clear_mcp_server_auth_secret_async(&server_id)
            }
            AiMessage::McpSetToolPolicy {
                server_id,
                tool_name,
                policy,
            } => self.set_mcp_tool_policy(&server_id, &tool_name, policy),
            _ => return None,
        };
        Some(actions)
    }

    fn save_mcp_server_from_editor(self: &Arc<Self>) -> Vec<HostAction> {
        let allow_insecure_http = self.config.read().allow_insecure_http;
        let (
            editing_id,
            transport,
            use_bearer,
            timeout_secs,
            name,
            command,
            args,
            env,
            url,
            auth_header,
            raw_secret,
        ) = {
            let ui = self.ui.read();
            (
                ui.mcp_ui.editing_server_id.clone(),
                ui.mcp_ui.editor_transport,
                ui.mcp_ui.editor_use_bearer,
                ui.mcp_ui.editor_timeout_secs,
                ui.inputs.mcp_name.text().trim().to_string(),
                ui.inputs.mcp_command.text().trim().to_string(),
                split_shell_args(ui.inputs.mcp_args.text()),
                parse_env_pairs(ui.inputs.mcp_env.text()),
                ui.inputs.mcp_url.text().trim().to_string(),
                ui.inputs.mcp_auth_header.text().trim().to_string(),
                Zeroizing::new(ui.inputs.mcp_auth_token.text().trim().to_string()),
            )
        };

        let server_id = editing_id.unwrap_or_else(|| Uuid::new_v4().to_string());
        let existing_policies = self
            .config
            .read()
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .map_or_default(|s| s.tool_policies.clone());
        let existing_enabled = self
            .config
            .read()
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .is_none_or(|s| s.enabled);

        let mut server = McpServerConfig {
            id: server_id,
            name,
            enabled: existing_enabled,
            transport,
            command,
            args,
            env,
            url,
            auth_header_name: if auth_header.is_empty() {
                "Authorization".to_string()
            } else {
                auth_header
            },
            auth_use_bearer_prefix: use_bearer,
            timeout_secs,
            tool_policies: existing_policies,
        };
        server.sanitize();

        if let Err(err_msg) = validate_mcp_server_localized(&server, allow_insecure_http) {
            self.ui.write().inputs.mcp_error = Some(err_msg);
            return vec![HostAction::NotifyPluginUi];
        }

        let toml_cfg = {
            let mut cfg = self.config.write();
            if let Some(slot) = cfg.mcp_servers.iter_mut().find(|s| s.id == server.id) {
                *slot = server.clone();
            } else if cfg.mcp_servers.len() >= MAX_MCP_SERVERS {
                self.ui.write().inputs.mcp_error = Some(
                    pawsh_core::global_i18n().fmt(AiAgentKey::mcp_err_max_servers(MAX_MCP_SERVERS)),
                );
                return vec![HostAction::NotifyPluginUi];
            } else {
                cfg.mcp_servers.push(server.clone());
            }
            cfg.sanitize();
            cfg.to_toml()
        };

        // Disconnect any stale pooled connection when server config changes.
        self.mcp_manager.disconnect_server_sync(&server.id);

        {
            let mut ui = self.ui.write();
            ui.mcp_ui.reset_editor();
            ui.mcp_ui.server_errors.remove(&server.id);
            ui.inputs.clear_mcp_editor_inputs();
            ui.feedback = Some(AiFeedback::Success(
                pawsh_core::global_i18n().fmt(AiAgentKey::mcp_feedback_saved(&server.name)),
            ));
        }

        // Persist optional HTTP auth token EXCLUSIVELY in OS Keychain off UI thread.
        if transport == McpTransportKind::StreamableHttp && !raw_secret.is_empty() {
            let sid = server.id.clone();
            let this = Arc::clone(self);
            let rt = self.runtime.read().clone();
            if let Some(rt) = rt {
                rt.spawn(async move {
                    match this.service.store_mcp_auth_secret(&sid, raw_secret).await {
                        Ok(()) => {
                            this.ui
                                .write()
                                .mcp_ui
                                .server_has_auth_secret
                                .insert(sid, true);
                        }
                        Err(err) => {
                            this.ui.write().feedback = Some(AiFeedback::Error(err.to_string()));
                        }
                    }
                    this.notify_ui();
                });
            } else {
                self.ui.write().feedback = Some(AiFeedback::Error(
                    pawsh_core::global_i18n()
                        .msg(AiKey::ErrorRuntimeUnavailable)
                        .into_owned(),
                ));
            }
        }

        HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
    }

    fn begin_edit_mcp_server(&self, server_id: &str) -> Vec<HostAction> {
        let Some(server) = self
            .config
            .read()
            .mcp_servers
            .iter()
            .find(|s| s.id == server_id)
            .cloned()
        else {
            return Vec::new();
        };
        let mut ui = self.ui.write();
        ui.mcp_ui.load_server_into_editor(&server);
        ui.inputs.mcp_name = TextEditState::new(server.name);
        ui.inputs.mcp_command = TextEditState::new(server.command);
        ui.inputs.mcp_args = TextEditState::new(server.args.join(" "));
        ui.inputs.mcp_env = TextEditState::new(format_env_pairs(&server.env));
        ui.inputs.mcp_url = TextEditState::new(server.url);
        ui.inputs.mcp_auth_header = TextEditState::new(server.auth_header_name);
        ui.inputs.mcp_auth_token.zeroize_and_clear();
        ui.inputs.mcp_reveal_auth_token = false;
        ui.inputs.mcp_error = None;
        ui.inputs.focused = Some(AiInputFocus::McpServerName);
        vec![HostAction::NotifyPluginUi]
    }

    fn delete_mcp_server(self: &Arc<Self>, server_id: &str) -> Vec<HostAction> {
        let removed_name = {
            let mut cfg = self.config.write();
            let Some(pos) = cfg.mcp_servers.iter().position(|s| s.id == server_id) else {
                return Vec::new();
            };
            let removed = cfg.mcp_servers.remove(pos);
            (removed.name, cfg.to_toml())
        };
        self.mcp_manager.disconnect_server_sync(server_id);
        let removed_probe = self.active_mcp_probes.lock().remove(server_id);
        if let Some(handle) = removed_probe {
            handle.cancel();
        }
        {
            let mut ui = self.ui.write();
            if ui.mcp_ui.editing_server_id.as_deref() == Some(server_id) {
                ui.mcp_ui.reset_editor();
                ui.inputs.clear_mcp_editor_inputs();
            }
            ui.mcp_ui.discovered_tools.remove(server_id);
            ui.mcp_ui.testing_servers.remove(server_id);
            ui.mcp_ui.server_errors.remove(server_id);
            ui.mcp_ui.server_has_auth_secret.remove(server_id);
            ui.feedback = Some(AiFeedback::Info(
                pawsh_core::global_i18n().fmt(AiAgentKey::mcp_feedback_removed(&removed_name.0)),
            ));
        }

        // Clean up any associated OS Keychain auth secret off UI thread.
        let rt = self.runtime.read().clone();
        if let Some(rt) = rt {
            let sid = server_id.to_string();
            let this = Arc::clone(self);
            rt.spawn(async move {
                let _ = this.service.clear_mcp_auth_secret(&sid).await;
            });
        }

        HostAction::save_plugin_config_and_notify(PLUGIN_ID, removed_name.1)
    }

    fn toggle_mcp_server_enabled(&self, server_id: &str) -> Vec<HostAction> {
        let (toml_cfg, now_disabled) = {
            let mut cfg = self.config.write();
            let Some(server) = cfg.mcp_servers.iter_mut().find(|s| s.id == server_id) else {
                return Vec::new();
            };
            server.enabled = !server.enabled;
            let now_disabled = !server.enabled;
            (cfg.to_toml(), now_disabled)
        };
        if now_disabled {
            self.mcp_manager.disconnect_server_sync(server_id);
        }
        HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
    }

    fn set_mcp_tool_policy(
        &self,
        server_id: &str,
        tool_name: &str,
        policy: McpToolPolicy,
    ) -> Vec<HostAction> {
        let toml_cfg = {
            let mut cfg = self.config.write();
            let Some(server) = cfg.mcp_servers.iter_mut().find(|s| s.id == server_id) else {
                return Vec::new();
            };
            server.set_tool_policy(tool_name, policy);
            cfg.to_toml()
        };
        HostAction::save_plugin_config_and_notify(PLUGIN_ID, toml_cfg)
    }

    fn clear_mcp_server_auth_secret_async(self: &Arc<Self>, server_id: &str) -> Vec<HostAction> {
        // Immediately drop any pooled HTTP client that cached the old Keychain auth token.
        self.mcp_manager.disconnect_server_sync(server_id);
        let Some(rt) = self.runtime.read().clone() else {
            self.ui.write().feedback = Some(AiFeedback::Error(
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            ));
            return vec![HostAction::NotifyPluginUi];
        };
        let sid = server_id.to_string();
        let this = Arc::clone(self);
        rt.spawn(async move {
            match this.service.clear_mcp_auth_secret(&sid).await {
                Ok(()) => {
                    let mut ui = this.ui.write();
                    ui.mcp_ui.server_has_auth_secret.insert(sid, false);
                    ui.feedback = Some(AiFeedback::Success(
                        pawsh_core::global_i18n()
                            .msg(AiAgentKey::McpFeedbackSecretCleared)
                            .into_owned(),
                    ));
                }
                Err(err) => {
                    this.ui.write().feedback = Some(AiFeedback::Error(err.to_string()));
                }
            }
            this.notify_ui();
        });
        vec![HostAction::NotifyPluginUi]
    }

    /// Asynchronously runs `initialize` + `tools/list` for a configured MCP server off the UI
    /// thread and updates discovered tools or surfaces any connection/protocol error clearly.
    pub fn refresh_mcp_server_tools_async(self: &Arc<Self>, server_id: &str) -> Vec<HostAction> {
        let (server, allow_insecure_http) = {
            let cfg = self.config.read();
            let Some(srv) = cfg.mcp_servers.iter().find(|s| s.id == server_id).cloned() else {
                return Vec::new();
            };
            (srv, cfg.allow_insecure_http)
        };
        let Some(rt) = self.runtime.read().clone() else {
            self.ui.write().mcp_ui.server_errors.insert(
                server.id,
                pawsh_core::global_i18n()
                    .msg(AiKey::ErrorRuntimeUnavailable)
                    .into_owned(),
            );
            return vec![HostAction::NotifyPluginUi];
        };

        // Cancel any prior in-flight probe for the same server.
        let prev_probe = self.active_mcp_probes.lock().remove(&server.id);
        if let Some(prev) = prev_probe {
            prev.cancel();
        }
        let probe_id = self.allocate_request_id();
        {
            let mut ui = self.ui.write();
            ui.mcp_ui.testing_servers.insert(server.id.clone());
            ui.mcp_ui.server_errors.remove(&server.id);
        }

        let cancel = StreamCancelToken::new();
        let cancel_task = cancel.clone();
        let this = Arc::clone(self);
        let sid_key = server.id.clone();
        let sid = server.id.clone();
        let server_name = server.name.clone();
        let mut probes_slot = self.active_mcp_probes.lock();
        let join = rt.spawn(async move {
            let auth_secret = if server.transport == McpTransportKind::StreamableHttp {
                match this.service.get_mcp_auth_secret(&sid).await {
                    Ok(sec) => sec,
                    Err(err) => {
                        let still_current = {
                            let mut guard = this.active_mcp_probes.lock();
                            if guard.get(&sid).is_some_and(|h| h.request_id() == probe_id)
                                && let Some(h) = guard.remove(&sid)
                            {
                                h.disarm_on_completion();
                                true
                            } else {
                                false
                            }
                        };
                        if !still_current || !*this.active.read() || cancel_task.is_cancelled() {
                            return;
                        }
                        {
                            let mut ui = this.ui.write();
                            ui.mcp_ui.testing_servers.remove(&sid);
                            ui.mcp_ui.server_errors.insert(sid, err.to_string());
                        }
                        this.notify_ui();
                        return;
                    }
                }
            } else {
                None
            };

            let outcome = McpClientManager::probe_and_list_tools(
                &server,
                allow_insecure_http,
                auth_secret,
                &cancel_task,
            )
            .await;

            let still_current = {
                let mut guard = this.active_mcp_probes.lock();
                if guard.get(&sid).is_some_and(|h| h.request_id() == probe_id)
                    && let Some(h) = guard.remove(&sid)
                {
                    h.disarm_on_completion();
                    true
                } else {
                    false
                }
            };
            if !still_current || !*this.active.read() || cancel_task.is_cancelled() {
                return;
            }
            {
                let mut ui = this.ui.write();
                ui.mcp_ui.testing_servers.remove(&sid);
                match outcome {
                    Ok((_init, tools)) => {
                        let count = tools.len();
                        ui.mcp_ui.discovered_tools.insert(sid.clone(), tools);
                        ui.mcp_ui.server_errors.remove(&sid);
                        ui.feedback = Some(AiFeedback::Success(
                            pawsh_core::global_i18n()
                                .fmt(AiAgentKey::mcp_feedback_refreshed(&server_name, count)),
                        ));
                    }
                    Err(err) => {
                        ui.mcp_ui.server_errors.insert(sid, err.to_string());
                    }
                }
            }
            this.notify_ui();
        });

        probes_slot.insert(
            sid_key,
            StreamingHandle::new(probe_id, cancel, Some(join.abort_handle())),
        );
        drop(probes_slot);
        vec![HostAction::NotifyPluginUi]
    }
}

/// Validates an [`McpServerConfig`] and returns a bilingual (`en` + `zh-CN`) error message for
/// the Preferences -> AI -> MCP Servers editor.
fn validate_mcp_server_localized(
    server: &McpServerConfig,
    allow_insecure_http: bool,
) -> Result<(), String> {
    let i18n = pawsh_core::global_i18n();
    if server.name.trim().is_empty() {
        return Err(i18n.msg(AiAgentKey::McpErrEmptyName).into_owned());
    }
    match server.transport {
        McpTransportKind::Stdio => {
            if server.command.trim().is_empty() {
                return Err(i18n.msg(AiAgentKey::McpErrEmptyCommand).into_owned());
            }
            if server.command.chars().any(char::is_control) {
                return Err(i18n.msg(AiAgentKey::McpErrCommandControlChars).into_owned());
            }
            Ok(())
        }
        McpTransportKind::StreamableHttp => {
            crate::providers::validate_base_url(&server.url, allow_insecure_http)
                .map(|_| ())
                .map_err(|e| i18n.fmt(AiAgentKey::mcp_err_invalid_url(&e.to_string())))
        }
    }
}
