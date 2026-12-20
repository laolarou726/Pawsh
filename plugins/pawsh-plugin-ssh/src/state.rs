//! Interactive UI state, Add/Edit Host draft validation, cached sidebar filtering/sorting,
//! and GPUI keyboard/paste input routing for `pawsh-plugin-ssh`.

use crate::quick_connect::{parse_quick_connect_target, profile_matches_query};
use gpui::{Keystroke, SharedString};
use pawsh_ssh::{
    AuthPrompt, HostKeyDecision, HostKeyPrompt, ProfileId, SshAuthMethod, SshProfile,
    SshProfileSource,
};
use std::cmp::Ordering;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

/// Identifies which text input inside `pawsh.ssh` currently receives keyboard typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SshInputFocus {
    SidebarFilter,
    HostDraft(HostDraftField),
    AuthSecret,
}

/// Editable text fields in the Add / Edit SSH Host modal.
#[repr(usize)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostDraftField {
    Name = 0,
    Hostname = 1,
    Port = 2,
    Username = 3,
    Group = 4,
    IdentityFile = 5,
    JumpHost = 6,
    StartupCommand = 7,
}

/// Authentication method choices presented in the Add / Edit Host segmented selector.
#[repr(usize)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostAuthChoice {
    #[default]
    Agent = 0,
    PrivateKey = 1,
    Password = 2,
}

/// Private UI messages dispatched through `HostAction::PluginMessage` to [`crate::SshUiPlugin`].
#[derive(Clone, Debug)]
pub enum SshUiMessage {
    ToggleSidebar,
    ConnectProfile(Arc<SshProfile>),
    ConnectProfileInSplit(Arc<SshProfile>),
    ConnectQuickTarget(String),
    OpenNewHostModal,
    OpenEditHostModal(Arc<SshProfile>),
    DeleteProfile(ProfileId),
    SaveHostDraft(Box<SshProfile>),
    CancelHostEditor,
    SubmitHostKeyDecision {
        session_id: pawsh_core::SessionId,
        request_id: u64,
        decision: HostKeyDecision,
    },
    SubmitAuthResponse {
        session_id: pawsh_core::SessionId,
        request_id: u64,
        secret: String,
    },
    CancelAuthPrompt {
        session_id: pawsh_core::SessionId,
        request_id: u64,
    },
    UpdateSidebarFilter(String),
    ToggleAuthVisibility,
    ToggleProfileFavorite(ProfileId),
    ReloadSshConfig,
    FocusInput(Option<SshInputFocus>),
    SetHostDraftAuth(HostAuthChoice),
    ToggleHostDraftFavorite,
    SetHostDraftColorTag(Option<String>),
    SetHostDraftValidationError(String),
}

/// Editable draft state for the Add / Edit SSH Host modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostEditorDraft {
    /// `None` when creating a new profile; `Some(profile_id)` when editing an existing saved host.
    pub editing_profile_id: Option<ProfileId>,
    pub name: String,
    pub hostname: String,
    pub port: String,
    pub username: String,
    pub group: String,
    pub auth: HostAuthChoice,
    pub identity_file: String,
    pub favorite: bool,
    pub color_tag: Option<String>,
    pub jump_host: String,
    pub startup_command: String,
    pub validation_error: Option<String>,
}

impl Default for HostEditorDraft {
    fn default() -> Self {
        Self::new_blank()
    }
}

impl HostEditorDraft {
    pub fn new_blank() -> Self {
        let default_user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_default();
        Self {
            editing_profile_id: None,
            name: String::new(),
            hostname: String::new(),
            port: "22".to_string(),
            username: default_user,
            group: String::new(),
            auth: HostAuthChoice::Agent,
            identity_file: "~/.ssh/id_ed25519".to_string(),
            favorite: false,
            color_tag: None,
            jump_host: String::new(),
            startup_command: String::new(),
            validation_error: None,
        }
    }

    /// Populates a draft from an existing saved or imported `~/.ssh/config` profile.
    ///
    /// Imported profiles open as a clone (`editing_profile_id = None`) so saving stores a new
    /// Pawsh-managed profile without modifying `~/.ssh/config`.
    pub fn from_profile(profile: &SshProfile) -> Self {
        let is_editable_saved = profile.source == SshProfileSource::UserSaved;
        let (auth, identity_file) = match &profile.auth {
            SshAuthMethod::PrivateKey { path, .. } => (
                HostAuthChoice::PrivateKey,
                path.to_string_lossy().to_string(),
            ),
            SshAuthMethod::Password | SshAuthMethod::KeyboardInteractive => (
                HostAuthChoice::Password,
                profile
                    .identity_file
                    .as_ref()
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_else(|| "~/.ssh/id_ed25519".to_string()),
            ),
            SshAuthMethod::Agent | SshAuthMethod::Auto => {
                if let Some(id_path) = &profile.identity_file {
                    (
                        HostAuthChoice::PrivateKey,
                        id_path.to_string_lossy().to_string(),
                    )
                } else {
                    (HostAuthChoice::Agent, "~/.ssh/id_ed25519".to_string())
                }
            }
        };

        Self {
            editing_profile_id: is_editable_saved.then(|| profile.id.clone()),
            name: profile.name.clone(),
            hostname: profile.host.clone(),
            port: profile.port.to_string(),
            username: profile.username.clone(),
            group: profile.group.clone().unwrap_or_default(),
            auth,
            identity_file,
            favorite: profile.favorite,
            color_tag: profile.color_tag.clone(),
            jump_host: profile.jump_host.clone().unwrap_or_default(),
            startup_command: profile.startup_command.clone().unwrap_or_default(),
            validation_error: None,
        }
    }

    pub fn field_value(&self, field: HostDraftField) -> &str {
        match field {
            HostDraftField::Name => &self.name,
            HostDraftField::Hostname => &self.hostname,
            HostDraftField::Port => &self.port,
            HostDraftField::Username => &self.username,
            HostDraftField::Group => &self.group,
            HostDraftField::IdentityFile => &self.identity_file,
            HostDraftField::JumpHost => &self.jump_host,
            HostDraftField::StartupCommand => &self.startup_command,
        }
    }

    pub fn field_value_mut(&mut self, field: HostDraftField) -> &mut String {
        match field {
            HostDraftField::Name => &mut self.name,
            HostDraftField::Hostname => &mut self.hostname,
            HostDraftField::Port => &mut self.port,
            HostDraftField::Username => &mut self.username,
            HostDraftField::Group => &mut self.group,
            HostDraftField::IdentityFile => &mut self.identity_file,
            HostDraftField::JumpHost => &mut self.jump_host,
            HostDraftField::StartupCommand => &mut self.startup_command,
        }
    }

    pub fn ordered_fields(&self) -> Vec<HostDraftField> {
        let mut fields = vec![
            HostDraftField::Name,
            HostDraftField::Hostname,
            HostDraftField::Port,
            HostDraftField::Username,
            HostDraftField::Group,
        ];
        if self.auth == HostAuthChoice::PrivateKey {
            fields.push(HostDraftField::IdentityFile);
        }
        fields.push(HostDraftField::JumpHost);
        fields.push(HostDraftField::StartupCommand);
        fields
    }

    /// Validates draft fields and produces a complete [`SshProfile`] ready to persist.
    pub fn validate_and_build(&self) -> Result<SshProfile, String> {
        let hostname = self.hostname.trim();
        if hostname.is_empty() {
            return Err("Hostname or IP address is required.".to_string());
        }
        if hostname.chars().any(char::is_whitespace) {
            return Err("Hostname must not contain whitespace.".to_string());
        }

        let username = self.username.trim();
        if username.is_empty() {
            return Err("Username is required.".to_string());
        }

        let port_str = self.port.trim();
        let port: u16 = if port_str.is_empty() {
            22
        } else {
            port_str
                .parse::<u16>()
                .ok()
                .filter(|&p| p >= 1)
                .ok_or_else(|| "Port must be a number between 1 and 65535.".to_string())?
        };

        let (auth, identity_file) = match self.auth {
            HostAuthChoice::Agent => (SshAuthMethod::Agent, None),
            HostAuthChoice::Password => (SshAuthMethod::Password, None),
            HostAuthChoice::PrivateKey => {
                let raw_path = self.identity_file.trim();
                if raw_path.is_empty() {
                    return Err(
                        "Identity file path is required when using Private Key auth.".to_string(),
                    );
                }
                let path = PathBuf::from(raw_path);
                (
                    SshAuthMethod::PrivateKey {
                        path: path.clone(),
                        passphrase_protected: false,
                    },
                    Some(path),
                )
            }
        };

        let display_name = {
            let n = self.name.trim();
            if n.is_empty() {
                if port == 22 {
                    format!("{username}@{hostname}")
                } else {
                    format!("{username}@{hostname}:{port}")
                }
            } else {
                n.to_string()
            }
        };

        let mut profile = SshProfile::new(display_name, hostname, username);
        if let Some(existing_id) = &self.editing_profile_id {
            profile.id = existing_id.clone();
        }
        profile.port = port;
        profile.auth = auth;
        profile.identity_file = identity_file;
        profile.group = {
            let g = self.group.trim();
            if g.is_empty() {
                None
            } else {
                Some(g.to_string())
            }
        };
        profile.favorite = self.favorite;
        profile.color_tag = self.color_tag.clone();
        profile.jump_host = {
            let j = self.jump_host.trim();
            if j.is_empty() {
                None
            } else {
                Some(j.to_string())
            }
        };
        profile.startup_command = {
            let s = self.startup_command.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        };
        profile.source = SshProfileSource::UserSaved;

        Ok(profile)
    }
}

/// Cached filtered & sorted profile index table for [`crate::sidebar`].
///
/// Recomputes ONLY when `filter` text or `profiles_version` changes — never per GPUI frame —
/// and pre-allocates row hover group names once on rebuild so per-frame sidebar rendering
/// executes zero sorts, zero string lowercasing, and zero `SshProfile` clones.
#[derive(Clone, Debug, Default)]
pub struct SidebarFilterCache {
    cached_filter: String,
    cached_profiles_version: u64,
    saved_indices: Vec<usize>,
    imported_indices: Vec<usize>,
    saved_groups: Vec<SharedString>,
    imported_groups: Vec<SharedString>,
    initialized: bool,
}

impl SidebarFilterCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensures the cached index vectors match `(filter, profiles_version)`.
    ///
    /// Returns `true` if a recomputation occurred, or `false` on an O(1) cache hit.
    pub fn ensure_fresh(
        &mut self,
        filter: &str,
        profiles_version: u64,
        saved: &[Arc<SshProfile>],
        imported: &[Arc<SshProfile>],
    ) -> bool {
        let trimmed = filter.trim();
        if self.initialized
            && self.cached_profiles_version == profiles_version
            && self.cached_filter == trimmed
        {
            return false;
        }

        self.cached_filter.clear();
        self.cached_filter.push_str(trimmed);
        self.cached_profiles_version = profiles_version;
        self.initialized = true;

        self.saved_indices.clear();
        for (idx, profile) in saved.iter().enumerate() {
            if profile_matches_query(profile, trimmed) {
                self.saved_indices.push(idx);
            }
        }
        self.saved_indices.sort_by(|&a, &b| {
            let pa = &saved[a];
            let pb = &saved[b];
            (!pa.favorite)
                .cmp(&(!pb.favorite))
                .then_with(|| cmp_ascii_case_insensitive(&pa.name, &pb.name))
        });

        self.saved_groups.clear();
        self.saved_groups.reserve(self.saved_indices.len());
        for &idx in &self.saved_indices {
            self.saved_groups.push(SharedString::from(format!(
                "ssh-sav-g-{:x}",
                saved[idx].id.as_u64()
            )));
        }

        self.imported_indices.clear();
        for (idx, profile) in imported.iter().enumerate() {
            if profile_matches_query(profile, trimmed) {
                self.imported_indices.push(idx);
            }
        }
        self.imported_indices
            .sort_by(|&a, &b| cmp_ascii_case_insensitive(&imported[a].name, &imported[b].name));

        self.imported_groups.clear();
        self.imported_groups.reserve(self.imported_indices.len());
        for &idx in &self.imported_indices {
            self.imported_groups.push(SharedString::from(format!(
                "ssh-imp-g-{:x}",
                imported[idx].id.as_u64()
            )));
        }

        true
    }

    #[inline]
    pub fn saved_indices(&self) -> &[usize] {
        &self.saved_indices
    }

    #[inline]
    pub fn imported_indices(&self) -> &[usize] {
        &self.imported_indices
    }

    #[inline]
    pub fn saved_group(&self, pos: usize) -> SharedString {
        self.saved_groups[pos].clone()
    }

    #[inline]
    pub fn imported_group(&self, pos: usize) -> SharedString {
        self.imported_groups[pos].clone()
    }

    /// Drops all cached indices and frees backing allocations (invoked on plugin deactivate).
    pub fn clear(&mut self) {
        self.cached_filter.clear();
        self.cached_filter.shrink_to_fit();
        self.saved_indices.clear();
        self.saved_indices.shrink_to_fit();
        self.imported_indices.clear();
        self.imported_indices.shrink_to_fit();
        self.saved_groups.clear();
        self.saved_groups.shrink_to_fit();
        self.imported_groups.clear();
        self.imported_groups.shrink_to_fit();
        self.initialized = false;
    }
}

/// Zero-allocation ASCII case-insensitive string comparator for sorting host names.
#[inline]
fn cmp_ascii_case_insensitive(a: &str, b: &str) -> Ordering {
    for (ca, cb) in a.chars().zip(b.chars()) {
        let ord = ca.to_ascii_lowercase().cmp(&cb.to_ascii_lowercase());
        if ord != Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}

/// Interactive UI state owned by [`crate::SshUiPlugin`].
#[derive(Clone, Debug, Default)]
pub struct SshUiState {
    pub focused_input: Option<SshInputFocus>,
    pub sidebar_filter: String,
    pub host_draft: HostEditorDraft,
    pub auth_input: String,
    pub auth_secret_visible: bool,
    pub auth_error: Option<String>,
    pub active_host_key: Option<HostKeyPrompt>,
    pub queued_host_keys: VecDeque<HostKeyPrompt>,
    pub active_auth: Option<AuthPrompt>,
    pub queued_auths: VecDeque<AuthPrompt>,
}

/// High-level result produced by keyboard/paste input routing in [`SshUiState`].
#[derive(Clone, Debug)]
pub enum InputOutcome {
    /// UI state changed locally; host should trigger a repaint.
    Repaint,
    /// Host Editor validated and produced a profile to persist.
    SaveHostDraft(Box<SshProfile>),
    /// Host Editor cancelled.
    CancelHostEditor,
    /// User pressed Enter on a quick-connect string in the sidebar filter.
    ConnectQuickTarget(String),
    /// User submitted credentials for the active auth prompt.
    SubmitAuth {
        session_id: pawsh_core::SessionId,
        request_id: u64,
        secret: String,
    },
    /// User cancelled the active auth prompt (Esc).
    CancelAuth {
        session_id: pawsh_core::SessionId,
        request_id: u64,
    },
    /// User rejected the active host key prompt (Esc).
    RejectHostKey {
        session_id: pawsh_core::SessionId,
        request_id: u64,
    },
}

impl SshUiState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_new_host(&mut self) {
        self.host_draft = HostEditorDraft::new_blank();
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    pub fn open_edit_host(&mut self, profile: &SshProfile) {
        self.host_draft = HostEditorDraft::from_profile(profile);
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    pub fn enqueue_host_key(&mut self, prompt: HostKeyPrompt) -> bool {
        if self.active_host_key.is_none() {
            self.active_host_key = Some(prompt);
            self.focused_input = None;
            true
        } else {
            self.queued_host_keys.push_back(prompt);
            false
        }
    }

    pub fn enqueue_auth(&mut self, prompt: AuthPrompt) -> bool {
        if self.active_auth.is_none() {
            let echo = matches!(
                &prompt.kind,
                pawsh_ssh::AuthPromptKind::KeyboardInteractive { echo: true, .. }
            );
            self.auth_input.clear();
            self.auth_secret_visible = echo;
            self.auth_error = None;
            self.active_auth = Some(prompt);
            self.focused_input = Some(SshInputFocus::AuthSecret);
            true
        } else {
            self.queued_auths.push_back(prompt);
            false
        }
    }

    /// Pops the next queued host-key prompt into `active_host_key`. Returns `true` if another prompt is ready.
    pub fn advance_host_key_queue(&mut self) -> bool {
        self.active_host_key = self.queued_host_keys.pop_front();
        if self.active_host_key.is_some() {
            self.focused_input = None;
            true
        } else {
            false
        }
    }

    /// Pops the next queued auth prompt into `active_auth`. Returns `true` if another prompt is ready.
    pub fn advance_auth_queue(&mut self) -> bool {
        self.auth_input.clear();
        self.auth_error = None;
        self.active_auth = self.queued_auths.pop_front();
        if let Some(ref next) = self.active_auth {
            let echo = matches!(
                &next.kind,
                pawsh_ssh::AuthPromptKind::KeyboardInteractive { echo: true, .. }
            );
            self.auth_secret_visible = echo;
            self.focused_input = Some(SshInputFocus::AuthSecret);
            true
        } else {
            if self.focused_input == Some(SshInputFocus::AuthSecret) {
                self.focused_input = None;
            }
            false
        }
    }

    pub fn close_host_editor(&mut self) {
        if matches!(self.focused_input, Some(SshInputFocus::HostDraft(_))) {
            self.focused_input = None;
        }
        self.host_draft.validation_error = None;
    }

    /// Removes all active/queued prompts associated with a closed session.
    /// Returns `(active_host_key_changed, active_auth_changed)`.
    pub fn purge_session_prompts(&mut self, session_id: pawsh_core::SessionId) -> (bool, bool) {
        self.queued_host_keys
            .retain(|p| p.session_id != session_id);
        self.queued_auths.retain(|p| p.session_id != session_id);

        let hk_changed = if self
            .active_host_key
            .as_ref()
            .is_some_and(|p| p.session_id == session_id)
        {
            self.advance_host_key_queue();
            true
        } else {
            false
        };

        let auth_changed = if self
            .active_auth
            .as_ref()
            .is_some_and(|p| p.session_id == session_id)
        {
            self.advance_auth_queue();
            true
        } else {
            false
        };

        (hk_changed, auth_changed)
    }

    /// Clears all transient UI state, inputs, drafts, and queued prompts (used on plugin deactivate).
    pub fn reset_all(&mut self) {
        self.focused_input = None;
        self.sidebar_filter.clear();
        self.sidebar_filter.shrink_to_fit();
        self.host_draft = HostEditorDraft::new_blank();
        self.auth_input.clear();
        self.auth_input.shrink_to_fit();
        self.auth_secret_visible = false;
        self.auth_error = None;
        self.active_host_key = None;
        self.queued_host_keys.clear();
        self.active_auth = None;
        self.queued_auths.clear();
    }

    /// Routes a keystroke for the active modal or focused sidebar filter.
    ///
    /// Returns `Some(outcome)` when consumed, or `None` to let the keystroke reach the terminal.
    pub fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> Option<InputOutcome> {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        // 1. Blocking Host Key verification sheet captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_HOST_KEY) {
            if key == "escape"
                && let Some(prompt) = &self.active_host_key
            {
                return Some(InputOutcome::RejectHostKey {
                    session_id: prompt.session_id,
                    request_id: prompt.request_id,
                });
            }
            return Some(InputOutcome::Repaint);
        }

        // 2. Blocking Auth prompt sheet captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_AUTH) {
            self.focused_input = Some(SshInputFocus::AuthSecret);
            if key == "escape" {
                if let Some(prompt) = &self.active_auth {
                    return Some(InputOutcome::CancelAuth {
                        session_id: prompt.session_id,
                        request_id: prompt.request_id,
                    });
                }
                return Some(InputOutcome::Repaint);
            }
            if key == "enter" {
                if let Some(prompt) = &self.active_auth {
                    let secret = std::mem::take(&mut self.auth_input);
                    return Some(InputOutcome::SubmitAuth {
                        session_id: prompt.session_id,
                        request_id: prompt.request_id,
                        secret,
                    });
                }
                return Some(InputOutcome::Repaint);
            }
            self.apply_text_editing(SshInputFocus::AuthSecret, keystroke);
            return Some(InputOutcome::Repaint);
        }

        // 3. Host Editor modal captures all keys while open.
        if active_overlay == Some(crate::OVERLAY_HOST_EDITOR) {
            let current_field = match self.focused_input {
                Some(SshInputFocus::HostDraft(f)) => f,
                _ => {
                    self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
                    HostDraftField::Name
                }
            };
            if key == "escape" {
                self.close_host_editor();
                return Some(InputOutcome::CancelHostEditor);
            }
            if key == "tab" {
                let order = self.host_draft.ordered_fields();
                if let Some(pos) = order.iter().position(|&f| f == current_field) {
                    let next_pos = if mods.shift {
                        if pos == 0 { order.len() - 1 } else { pos - 1 }
                    } else {
                        (pos + 1) % order.len()
                    };
                    self.focused_input = Some(SshInputFocus::HostDraft(order[next_pos]));
                }
                return Some(InputOutcome::Repaint);
            }
            if key == "enter" {
                return match self.host_draft.validate_and_build() {
                    Ok(profile) => {
                        self.close_host_editor();
                        Some(InputOutcome::SaveHostDraft(Box::new(profile)))
                    }
                    Err(err) => {
                        self.host_draft.validation_error = Some(err);
                        Some(InputOutcome::Repaint)
                    }
                };
            }
            self.apply_text_editing(SshInputFocus::HostDraft(current_field), keystroke);
            return Some(InputOutcome::Repaint);
        }

        // 4. Sidebar filter input (only when no other modal is open and sidebar is visible).
        if active_overlay.is_none()
            && sidebar_visible
            && self.focused_input == Some(SshInputFocus::SidebarFilter)
        {
            if key == "escape" {
                self.focused_input = None;
                self.sidebar_filter.clear();
                return Some(InputOutcome::Repaint);
            }
            if key == "enter" {
                if let Some(target) = parse_quick_connect_target(&self.sidebar_filter) {
                    return Some(InputOutcome::ConnectQuickTarget(target));
                }
                return Some(InputOutcome::Repaint);
            }
            if self.apply_text_editing(SshInputFocus::SidebarFilter, keystroke) {
                return Some(InputOutcome::Repaint);
            }
        }

        None
    }

    /// Routes clipboard paste text to the focused SSH text input, if any.
    pub fn handle_paste(
        &mut self,
        text: &str,
        active_overlay: Option<&str>,
        sidebar_visible: bool,
    ) -> bool {
        let sanitized: String = text.chars().filter(|&c| c != '\r' && c != '\n').collect();
        if sanitized.is_empty() {
            return false;
        }

        if active_overlay == Some(crate::OVERLAY_AUTH) {
            self.auth_input.push_str(&sanitized);
            self.auth_error = None;
            return true;
        }

        if active_overlay == Some(crate::OVERLAY_HOST_EDITOR) {
            let field = match self.focused_input {
                Some(SshInputFocus::HostDraft(f)) => f,
                _ => HostDraftField::Hostname,
            };
            self.append_to_host_field(field, &sanitized);
            return true;
        }

        if active_overlay.is_none()
            && sidebar_visible
            && self.focused_input == Some(SshInputFocus::SidebarFilter)
        {
            self.sidebar_filter.push_str(&sanitized);
            return true;
        }

        false
    }

    fn apply_text_editing(&mut self, focus: SshInputFocus, keystroke: &Keystroke) -> bool {
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        let clear_line =
            (key == "backspace" && (mods.platform || mods.control)) || (key == "u" && mods.control);
        if clear_line {
            return self.mutate_buffer(focus, |buf| {
                if buf.is_empty() {
                    false
                } else {
                    buf.clear();
                    true
                }
            });
        }

        if key == "backspace" {
            return self.mutate_buffer(focus, |buf| buf.pop().is_some());
        }

        // Let Cmd/Ctrl shortcuts (e.g. Cmd+V paste, Cmd+B toggle) pass through cleanly.
        if mods.platform || mods.control {
            return false;
        }

        let text_to_insert: Option<&str> = if let Some(ch) = keystroke.key_char.as_deref() {
            if !ch.is_empty() && !ch.chars().all(char::is_control) {
                Some(ch)
            } else {
                None
            }
        } else if key == "space" {
            Some(" ")
        } else if key.chars().count() == 1 && !mods.alt {
            Some(key)
        } else {
            None
        };

        let Some(text) = text_to_insert else {
            return false;
        };

        if let SshInputFocus::HostDraft(field) = focus {
            return self.append_to_host_field(field, text);
        }

        self.mutate_buffer(focus, |buf| {
            buf.push_str(text);
            true
        })
    }

    fn append_to_host_field(&mut self, field: HostDraftField, text: &str) -> bool {
        if field == HostDraftField::Port {
            let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                return false;
            }
            let buf = self.host_draft.field_value_mut(field);
            let mut changed = false;
            for ch in digits.chars() {
                if buf.len() < 5 {
                    buf.push(ch);
                    changed = true;
                }
            }
            if changed {
                self.host_draft.validation_error = None;
            }
            return changed;
        }

        self.host_draft.field_value_mut(field).push_str(text);
        self.host_draft.validation_error = None;
        true
    }

    fn mutate_buffer(
        &mut self,
        focus: SshInputFocus,
        edit: impl FnOnce(&mut String) -> bool,
    ) -> bool {
        match focus {
            SshInputFocus::SidebarFilter => edit(&mut self.sidebar_filter),
            SshInputFocus::HostDraft(field) => {
                let changed = edit(self.host_draft.field_value_mut(field));
                if changed {
                    self.host_draft.validation_error = None;
                }
                changed
            }
            SshInputFocus::AuthSecret => {
                let changed = edit(&mut self.auth_input);
                if changed {
                    self.auth_error = None;
                }
                changed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, key_char: Option<&str>) -> Keystroke {
        Keystroke {
            modifiers: Modifiers::default(),
            key: key.to_string(),
            key_char: key_char.map(str::to_string),
        }
    }

    #[test]
    fn host_draft_validation_and_build() {
        let mut draft = HostEditorDraft::new_blank();
        draft.hostname = "".into();
        draft.username = "ubuntu".into();
        assert!(draft.validate_and_build().is_err());

        draft.hostname = "10.0.0.5".into();
        draft.port = "2222".into();
        draft.group = "Production".into();
        draft.auth = HostAuthChoice::PrivateKey;
        draft.identity_file = "~/.ssh/id_ed25519".into();
        draft.favorite = true;

        let profile = draft.validate_and_build().expect("valid profile");
        assert_eq!(profile.name, "ubuntu@10.0.0.5:2222");
        assert_eq!(profile.port, 2222);
        assert_eq!(profile.group.as_deref(), Some("Production"));
        assert!(profile.favorite);
        assert!(matches!(profile.auth, SshAuthMethod::PrivateKey { .. }));
    }

    #[test]
    fn sidebar_filter_cache_hits_and_recomputes_only_on_change() {
        let mut p1 = SshProfile::new("zeta-box", "10.0.0.1", "ops");
        p1.favorite = false;
        let mut p2 = SshProfile::new("alpha-box", "10.0.0.2", "ops");
        p2.favorite = false;
        let mut p3 = SshProfile::new("prod-fav", "10.0.0.3", "deploy");
        p3.favorite = true;

        let saved = vec![Arc::new(p1), Arc::new(p2), Arc::new(p3)];
        let imported = vec![
            Arc::new(SshProfile::new("bastion-z", "bastion-z.local", "root")),
            Arc::new(SshProfile::new("bastion-a", "bastion-a.local", "root")),
        ];

        let mut cache = SidebarFilterCache::new();
        // First call computes and sorts (favorites first, then alphabetical)
        assert!(cache.ensure_fresh("", 1, &saved, &imported));
        assert_eq!(cache.saved_indices(), &[2, 1, 0]);
        assert_eq!(cache.imported_indices(), &[1, 0]);

        // Identical filter & version -> O(1) cache hit (no recompute!)
        assert!(!cache.ensure_fresh("", 1, &saved, &imported));
        assert!(!cache.ensure_fresh("   ", 1, &saved, &imported));

        // Changing filter invalidates & recomputes
        assert!(cache.ensure_fresh("box", 1, &saved, &imported));
        assert_eq!(cache.saved_indices(), &[1, 0]);
        assert!(cache.imported_indices().is_empty());

        // Same filter, bumped profiles_version -> recomputes
        assert!(cache.ensure_fresh("box", 2, &saved, &imported));
    }

    #[test]
    fn auth_and_host_editor_keyboard_and_paste_routing() {
        let mut ui = SshUiState::new();
        let sid = pawsh_core::SessionId::new();
        ui.enqueue_auth(AuthPrompt {
            request_id: 42,
            session_id: sid,
            host: "example.com".into(),
            username: "ops".into(),
            kind: pawsh_ssh::AuthPromptKind::Password,
        });

        assert!(matches!(
            ui.handle_key_down(&ks("p", Some("p")), Some(crate::OVERLAY_AUTH), true),
            Some(InputOutcome::Repaint)
        ));
        assert!(ui.handle_paste("ass\n", Some(crate::OVERLAY_AUTH), true));
        assert_eq!(ui.auth_input, "pass");

        assert!(matches!(
            ui.handle_key_down(&ks("backspace", None), Some(crate::OVERLAY_AUTH), true),
            Some(InputOutcome::Repaint)
        ));
        match ui.handle_key_down(&ks("enter", None), Some(crate::OVERLAY_AUTH), true) {
            Some(InputOutcome::SubmitAuth {
                request_id: 42,
                secret,
                ..
            }) => assert_eq!(secret, "pas"),
            other => panic!("expected SubmitAuth, got {other:?}"),
        }

        // Port field accepts digits only on paste too
        ui.open_new_host();
        ui.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Port));
        ui.host_draft.port.clear();
        assert!(ui.handle_paste("22abc22", Some(crate::OVERLAY_HOST_EDITOR), true));
        assert_eq!(ui.host_draft.port, "2222");
    }
}
