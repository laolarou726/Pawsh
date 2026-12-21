//! State, target discovery (via `WorkspaceHub` or single-window fallback), production safety
//! guard, command history, and UTF-8 cursor editing for `pawsh.broadcast`.

use pawsh_core::{SessionId, WindowId};
use pawsh_plugin_api::{BroadcastTargetInfo, HostAction, ServiceRegistry, WorkspaceHub};
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::TextEditState;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::Arc;

const MAX_HISTORY_ENTRIES: usize = 200;

const fn default_true() -> bool {
    true
}

/// Persisted configuration stored under `[plugins.settings."pawsh.broadcast"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BroadcastConfig {
    #[serde(default = "default_true")]
    pub auto_select_current_window: bool,
    #[serde(default = "default_true")]
    pub require_prod_confirm: bool,
}

impl Default for BroadcastConfig {
    fn default() -> Self {
        Self {
            auto_select_current_window: true,
            require_prod_confirm: true,
        }
    }
}

impl BroadcastConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        value
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default()
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }
}

/// Plugin-private UI messages routed through [`HostAction::PluginMessage`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BroadcastMessage {
    ToggleMode,
    CloseMode,
    FocusInput,
    SetSelection {
        anchor: Option<usize>,
        cursor: usize,
    },
    ToggleTarget(SessionId),
    SelectAll(Vec<SessionId>),
    SelectCurrentWindow(Vec<SessionId>),
    SelectNonProd(Vec<SessionId>),
    ClearTargets,
    ToggleProdConfirmed,
    SendCurrentInput {
        targets: Vec<BroadcastTargetInfo>,
        append_cr: bool,
    },
    SendRawBytes {
        targets: Vec<BroadcastTargetInfo>,
        bytes: Vec<u8>,
    },
    ClearInput,
}

/// Returns `true` if an optional environment tag denotes a production environment.
#[inline]
pub fn is_prod_env_tag(tag: Option<&str>) -> bool {
    let Some(raw) = tag else {
        return false;
    };
    let lower = raw.trim().to_ascii_lowercase();
    lower == "prod"
        || lower == "production"
        || lower == "prd"
        || lower.starts_with("prod-")
        || lower.ends_with("-prod")
        || lower.contains("production")
}

/// Resolves the shared [`WorkspaceHub`] trait object from [`ServiceRegistry`] (registered as
/// `Arc<dyn WorkspaceHub>`).
pub fn resolve_workspace_hub(services: &ServiceRegistry) -> Option<Arc<dyn WorkspaceHub>> {
    services
        .get::<Arc<dyn WorkspaceHub>>()
        .map(|entry| Arc::clone(&*entry))
}

/// Discovers all open terminal panes across all windows via [`WorkspaceHub`], gracefully
/// falling back to the current window's [`WorkspaceRenderView::all_sessions`] when no hub is
/// registered.
pub fn collect_targets(view: &WorkspaceRenderView<'_>) -> Vec<BroadcastTargetInfo> {
    if let Some(hub) = resolve_workspace_hub(view.services) {
        let targets = hub.list_targets();
        if !targets.is_empty() {
            return targets;
        }
    }

    // Fallback: synthesize targets from the active window's session summaries
    view.all_sessions
        .iter()
        .map(|s| {
            let tab_title = view
                .tabs
                .iter()
                .find(|t| t.id == s.tab_id)
                .map_or_else(|| s.title.clone(), |t| t.title.clone());
            let env_tag = view
                .active_session
                .filter(|active| active.id == s.session_id)
                .and_then(|active| active.target.env_tag.clone());
            BroadcastTargetInfo {
                window_id: view.window_id,
                window_title: "Pawsh".to_string(),
                tab_id: s.tab_id,
                tab_title,
                pane_id: s.pane_id,
                session_id: s.session_id,
                label: s.title.clone(),
                transport_id: s.transport_id.clone(),
                env_tag,
                connected: matches!(s.connection_state, pawsh_core::ConnectionState::Connected),
            }
        })
        .collect()
}

/// Shared runtime state for `pawsh.broadcast`.
#[derive(Clone, Debug, Default)]
pub struct BroadcastState {
    pub active: bool,
    pub config: BroadcastConfig,
    pub broadcast_open: bool,
    pub input_focused: bool,
    pub selected_sessions: HashSet<SessionId>,
    pub input_edit: TextEditState,
    pub input_buffer: String,
    pub cursor_byte: usize,
    pub history: Vec<String>,
    pub history_index: Option<usize>,
    pub draft_before_history: String,
    pub prod_confirmed: bool,
    pub last_broadcast: Option<(usize, usize)>,
}

impl BroadcastState {
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>) {
        self.config = BroadcastConfig::from_toml(raw_config);
        self.active = true;
    }

    pub fn deactivate(&mut self) {
        self.active = false;
        self.broadcast_open = false;
        self.input_focused = false;
        self.selected_sessions.clear();
        self.input_edit.clear();
        self.sync_input_mirrors();
        self.history_index = None;
        self.prod_confirmed = false;
        self.last_broadcast = None;
    }

    pub fn open_bar(&mut self, targets: &[BroadcastTargetInfo], current_window: WindowId) {
        self.broadcast_open = true;
        self.input_focused = true;
        self.prod_confirmed = false;
        if self.selected_sessions.is_empty() && self.config.auto_select_current_window {
            let win_ids: Vec<SessionId> = targets
                .iter()
                .filter(|t| t.window_id == current_window)
                .map(|t| t.session_id)
                .collect();
            if win_ids.is_empty() {
                self.selected_sessions
                    .extend(targets.iter().map(|t| t.session_id));
            } else {
                self.selected_sessions.extend(win_ids);
            }
        }
    }

    pub fn close_bar(&mut self) {
        self.broadcast_open = false;
        self.input_focused = false;
        self.prod_confirmed = false;
    }

    pub fn toggle_target(&mut self, session_id: SessionId) {
        if !self.selected_sessions.remove(&session_id) {
            self.selected_sessions.insert(session_id);
        }
        // Reset production arming whenever target membership changes
        self.prod_confirmed = false;
    }

    pub fn set_targets(&mut self, session_ids: impl IntoIterator<Item = SessionId>) {
        self.selected_sessions.clear();
        self.selected_sessions.extend(session_ids);
        self.prod_confirmed = false;
    }

    pub fn forget_session(&mut self, session_id: SessionId) {
        if self.selected_sessions.remove(&session_id) {
            self.prod_confirmed = false;
        }
    }

    /// Returns ordered selected live session IDs present in `targets`.
    pub fn active_selected_ids(&self, targets: &[BroadcastTargetInfo]) -> Vec<SessionId> {
        targets
            .iter()
            .filter(|t| self.selected_sessions.contains(&t.session_id))
            .map(|t| t.session_id)
            .collect()
    }

    /// Counts how many currently selected targets carry a production environment tag.
    pub fn selected_prod_count(&self, targets: &[BroadcastTargetInfo]) -> usize {
        targets
            .iter()
            .filter(|t| {
                self.selected_sessions.contains(&t.session_id)
                    && is_prod_env_tag(t.env_tag.as_deref())
            })
            .count()
    }

    /// Returns `true` when sending is blocked until the operator arms production confirmation.
    pub fn is_blocked_by_prod_guard(&self, targets: &[BroadcastTargetInfo]) -> bool {
        self.config.require_prod_confirm
            && self.selected_prod_count(targets) > 0
            && !self.prod_confirmed
    }

    /// Builds a [`HostAction::SendBroadcastInput`] action for the current buffer (recording
    /// history on non-empty lines) or refuses if empty / no targets / prod-guarded.
    pub fn dispatch_current_input(
        &mut self,
        targets: &[BroadcastTargetInfo],
        append_cr: bool,
    ) -> Vec<HostAction> {
        let session_ids = self.active_selected_ids(targets);
        if session_ids.is_empty() || self.is_blocked_by_prod_guard(targets) {
            return vec![HostAction::NotifyPluginUi];
        }

        let cmd_text = self.input_edit.text().to_string();
        if cmd_text.is_empty() && !append_cr {
            return Vec::new();
        }

        let mut bytes = cmd_text.as_bytes().to_vec();
        if append_cr {
            bytes.push(b'\r');
        }
        let byte_len = bytes.len();

        if !cmd_text.trim().is_empty() && self.history.last() != Some(&cmd_text) {
            self.history.push(cmd_text);
            if self.history.len() > MAX_HISTORY_ENTRIES {
                let overflow = self.history.len() - MAX_HISTORY_ENTRIES;
                self.history.drain(..overflow);
            }
        }

        self.input_edit.clear();
        self.sync_input_mirrors();
        self.history_index = None;
        self.draft_before_history.clear();
        self.last_broadcast = Some((session_ids.len(), byte_len));

        vec![
            HostAction::SendBroadcastInput { session_ids, bytes },
            HostAction::NotifyPluginUi,
        ]
    }

    /// Dispatches raw control bytes (e.g. `Ctrl+C` = `\x03`) to selected targets respecting the
    /// production safety guard.
    pub fn dispatch_raw_bytes(
        &mut self,
        targets: &[BroadcastTargetInfo],
        bytes: Vec<u8>,
    ) -> Vec<HostAction> {
        let session_ids = self.active_selected_ids(targets);
        if session_ids.is_empty() || bytes.is_empty() || self.is_blocked_by_prod_guard(targets) {
            return vec![HostAction::NotifyPluginUi];
        }
        self.last_broadcast = Some((session_ids.len(), bytes.len()));
        vec![
            HostAction::SendBroadcastInput { session_ids, bytes },
            HostAction::NotifyPluginUi,
        ]
    }

    // --- UTF-8 Cursor Editing, Selection & History ---

    pub fn sync_input_mirrors(&mut self) {
        if self.input_buffer != self.input_edit.text() {
            self.input_buffer.clear();
            self.input_buffer.push_str(self.input_edit.text());
        }
        self.cursor_byte = self.input_edit.cursor();
    }

    pub fn set_input_selection(&mut self, anchor: Option<usize>, cursor: usize) {
        self.input_edit.set_selection(anchor, cursor);
        self.sync_input_mirrors();
    }

    pub fn select_all_input(&mut self) {
        self.input_edit.select_all();
        self.sync_input_mirrors();
    }

    pub fn insert_str(&mut self, text: &str) {
        if self.input_edit.insert_str(text) {
            self.sync_input_mirrors();
            self.history_index = None;
        }
    }

    pub fn backspace(&mut self) -> bool {
        if self.input_edit.backspace() {
            self.sync_input_mirrors();
            self.history_index = None;
            true
        } else {
            false
        }
    }

    pub fn delete_word_backward(&mut self) -> bool {
        if self.input_edit.delete_word_backward() {
            self.sync_input_mirrors();
            self.history_index = None;
            true
        } else {
            false
        }
    }

    pub fn delete_to_line_start(&mut self) -> bool {
        if self.input_edit.delete_to_line_start() {
            self.sync_input_mirrors();
            self.history_index = None;
            true
        } else {
            false
        }
    }

    pub fn delete_forward(&mut self) -> bool {
        if self.input_edit.delete() {
            self.sync_input_mirrors();
            self.history_index = None;
            true
        } else {
            false
        }
    }

    pub fn delete_word_forward(&mut self) -> bool {
        if self.input_edit.delete_word_forward() {
            self.sync_input_mirrors();
            self.history_index = None;
            true
        } else {
            false
        }
    }

    pub fn clear_input(&mut self) -> bool {
        if self.input_edit.is_empty() {
            return false;
        }
        self.input_edit.clear();
        self.sync_input_mirrors();
        self.history_index = None;
        true
    }

    pub fn move_left(&mut self) {
        self.input_edit.move_left(false, false);
        self.sync_input_mirrors();
    }

    pub fn move_right(&mut self) {
        self.input_edit.move_right(false, false);
        self.sync_input_mirrors();
    }

    pub fn move_home(&mut self) {
        self.input_edit.move_home(false);
        self.sync_input_mirrors();
    }

    pub fn move_end(&mut self) {
        self.input_edit.move_end(false);
        self.sync_input_mirrors();
    }

    pub fn history_prev(&mut self) -> bool {
        if self.history.is_empty() {
            return false;
        }
        let next_idx = match self.history_index {
            None => {
                self.draft_before_history = self.input_edit.text().to_string();
                self.history.len() - 1
            }
            Some(0) => 0,
            Some(i) => i - 1,
        };
        self.history_index = Some(next_idx);
        let entry = self.history[next_idx].clone();
        self.input_edit.set_text(entry);
        self.sync_input_mirrors();
        true
    }

    pub fn history_next(&mut self) -> bool {
        let Some(curr) = self.history_index else {
            return false;
        };
        if curr + 1 >= self.history.len() {
            self.history_index = None;
            let draft = std::mem::take(&mut self.draft_before_history);
            self.input_edit.set_text(draft);
        } else {
            let next_idx = curr + 1;
            self.history_index = Some(next_idx);
            let entry = self.history[next_idx].clone();
            self.input_edit.set_text(entry);
        }
        self.sync_input_mirrors();
        true
    }

    pub fn split_input_at_cursor(&self) -> (&str, &str) {
        self.input_edit.cursor_split()
    }
}
