//! Interactive state, form drafts, filtering, Quick Connect resolution, and GPUI
//! keyboard routing for all SSH sidebar and modal views.

use gpui::Keystroke;
use pawsh_core::{
    HostKeyDecision, PaneId, ProfileId, SshAuthMethod, SshProfile, SshProfileSource, TabId,
};
use std::path::PathBuf;

/// Identifies which text input inside `ssh_ui` currently receives keyboard typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SshInputFocus {
    SidebarFilter,
    QuickConnect,
    HostDraft(HostDraftField),
    AuthSecret,
}

/// Editable text fields in the Add / Edit SSH Host modal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HostDraftField {
    Name,
    Hostname,
    Port,
    Username,
    Group,
    IdentityFile,
    JumpHost,
    StartupCommand,
}

/// Authentication method choices presented in the Add / Edit Host segmented selector.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum HostAuthChoice {
    #[default]
    Agent,
    PrivateKey,
    Password,
}

/// Built-in workspace commands exposed inside the Quick Connect & Command Palette.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QuickCommand {
    NewLocalTab,
    SplitRight,
    SplitDown,
    ToggleSidebar,
    ToggleAcrylicBlur,
    OpenThemeSettings,
    AddNewSshHost,
}

impl QuickCommand {
    pub const ALL: [Self; 7] = [
        Self::NewLocalTab,
        Self::SplitRight,
        Self::SplitDown,
        Self::ToggleSidebar,
        Self::ToggleAcrylicBlur,
        Self::OpenThemeSettings,
        Self::AddNewSshHost,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::NewLocalTab => "New Local Tab",
            Self::SplitRight => "Split Right",
            Self::SplitDown => "Split Down",
            Self::ToggleSidebar => "Toggle Sidebar",
            Self::ToggleAcrylicBlur => "Toggle Acrylic Blur",
            Self::OpenThemeSettings => "Open Theme Settings",
            Self::AddNewSshHost => "Add New SSH Host",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::NewLocalTab => "Open a new local PTY shell tab",
            Self::SplitRight => "Split the focused pane side-by-side",
            Self::SplitDown => "Split the focused pane top-to-bottom",
            Self::ToggleSidebar => "Show or hide the SSH & Sessions sidebar",
            Self::ToggleAcrylicBlur => "Cycle Acrylic, Transparent, and Opaque backdrop modes",
            Self::OpenThemeSettings => "Open live Theme, Color & Acrylic settings panel",
            Self::AddNewSshHost => "Create a new saved SSH host profile",
        }
    }

    pub fn shortcut_hint(self) -> &'static str {
        #[cfg(target_os = "macos")]
        {
            match self {
                Self::NewLocalTab => "⌘T",
                Self::SplitRight => "⌘D",
                Self::SplitDown => "⌘⇧D",
                Self::ToggleSidebar => "⌘B",
                Self::ToggleAcrylicBlur => "⌘⌥U",
                Self::OpenThemeSettings => "⌘,",
                Self::AddNewSshHost => "⌘⇧H",
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            match self {
                Self::NewLocalTab => "^⇧T",
                Self::SplitRight => "^⇧D",
                Self::SplitDown => "^⇧E",
                Self::ToggleSidebar => "^⇧B",
                Self::ToggleAcrylicBlur => "^⌥U",
                Self::OpenThemeSettings => "^,",
                Self::AddNewSshHost => "^⇧H",
            }
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::NewLocalTab => ">_",
            Self::SplitRight => "◫",
            Self::SplitDown => "⬓",
            Self::ToggleSidebar => "◧",
            Self::ToggleAcrylicBlur => "◐",
            Self::OpenThemeSettings => "⚙",
            Self::AddNewSshHost => "+",
        }
    }

    pub fn icon(self) -> crate::icons::IconName {
        use crate::icons::IconName;
        match self {
            Self::NewLocalTab => IconName::Terminal,
            Self::SplitRight => IconName::SplitHorizontal,
            Self::SplitDown => IconName::SplitVertical,
            Self::ToggleSidebar => IconName::Sidebar,
            Self::ToggleAcrylicBlur => IconName::Layers,
            Self::OpenThemeSettings => IconName::Settings,
            Self::AddNewSshHost => IconName::Plus,
        }
    }
}

/// Unified action enum emitted by all SSH sidebar and modal controls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SshUiAction {
    ConnectProfile(SshProfile),
    ConnectProfileInSplit(SshProfile),
    ConnectQuickTarget(String),
    OpenNewHostModal,
    OpenEditHostModal(SshProfile),
    DeleteProfile(String),
    SaveHostDraft(SshProfile),
    CancelModal,
    SubmitHostKeyDecision {
        prompt_id: u64,
        decision: HostKeyDecision,
    },
    SubmitAuthResponse {
        prompt_id: u64,
        secret: String,
    },
    CancelAuthPrompt {
        prompt_id: u64,
    },
    UpdateSidebarFilter(String),
    UpdateQuickConnectInput(String),
    UpdateHostDraftField(HostDraftField, String),
    UpdateAuthInput(String),
    ToggleAuthVisibility,
    // Additional interactive UI actions
    FocusSession {
        tab_id: TabId,
        pane_id: PaneId,
    },
    CloseSession {
        pane_id: PaneId,
    },
    ToggleProfileFavorite(String),
    ReloadSshConfig,
    ExecuteQuickCommand(QuickCommand),
    FocusInput(Option<SshInputFocus>),
    SetHostDraftAuth(HostAuthChoice),
    ToggleHostDraftFavorite,
    SetHostDraftColorTag(Option<String>),
    SelectQuickConnectIndex(usize),
    CopyFingerprint(String),
    SetHostDraftValidationError(String),
}

/// Editable draft state for the Add / Edit SSH Host modal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostEditorDraft {
    /// `None` when creating a new profile; `Some(profile_id)` when editing an existing saved host.
    pub editing_profile_id: Option<String>,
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
    /// Pawsh-managed profile without overwriting `~/.ssh/config`.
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
            editing_profile_id: if is_editable_saved {
                Some(profile.id.0.clone())
            } else {
                None
            },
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

    /// Validates draft fields and produces a complete [`SshProfile`] ready to save.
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
            profile.id = ProfileId(existing_id.clone());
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

/// Interactive UI state for the SSH sidebar, Quick Connect palette, Host Editor, and Auth modals.
#[derive(Clone, Debug, Default)]
pub struct SshUiState {
    pub focused_input: Option<SshInputFocus>,
    pub sidebar_filter: String,
    pub quick_connect_input: String,
    pub quick_connect_selected: usize,
    pub host_draft: HostEditorDraft,
    pub auth_input: String,
    pub auth_secret_visible: bool,
    pub auth_error: Option<String>,
    pub active_auth_prompt_id: Option<u64>,
    pub active_host_key_prompt_id: Option<u64>,
}

impl SshUiState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_quick_connect(&mut self) {
        self.quick_connect_input.clear();
        self.quick_connect_selected = 0;
        self.focused_input = Some(SshInputFocus::QuickConnect);
    }

    pub fn open_new_host(&mut self) {
        self.host_draft = HostEditorDraft::new_blank();
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    pub fn open_edit_host(&mut self, profile: &SshProfile) {
        self.host_draft = HostEditorDraft::from_profile(profile);
        self.focused_input = Some(SshInputFocus::HostDraft(HostDraftField::Name));
    }

    pub fn open_auth_prompt(&mut self, prompt_id: u64, echo_visible: bool) {
        self.auth_input.clear();
        self.auth_secret_visible = echo_visible;
        self.auth_error = None;
        self.active_auth_prompt_id = Some(prompt_id);
        self.focused_input = Some(SshInputFocus::AuthSecret);
    }

    pub fn open_host_key_prompt(&mut self, prompt_id: u64) {
        self.active_host_key_prompt_id = Some(prompt_id);
        self.focused_input = None;
    }

    pub fn close_modal(&mut self) {
        if !matches!(self.focused_input, Some(SshInputFocus::SidebarFilter)) {
            self.focused_input = None;
        }
        self.auth_input.clear();
        self.auth_error = None;
        self.active_auth_prompt_id = None;
        self.active_host_key_prompt_id = None;
        self.host_draft.validation_error = None;
    }

    /// Applies UI-local mutations for an [`SshUiAction`] (typing, focus changes, toggles,
    /// draft edits, modal initialization). `PawshApp` can invoke this before handling
    /// side-effect actions like connecting, saving to disk, or replying to SSH prompts.
    pub fn apply_action(&mut self, action: &SshUiAction) {
        match action {
            SshUiAction::OpenNewHostModal => self.open_new_host(),
            SshUiAction::OpenEditHostModal(profile) => self.open_edit_host(profile),
            SshUiAction::CancelModal | SshUiAction::CancelAuthPrompt { .. } => self.close_modal(),
            SshUiAction::UpdateSidebarFilter(q) => {
                self.sidebar_filter = q.clone();
            }
            SshUiAction::UpdateQuickConnectInput(q) => {
                self.quick_connect_input = q.clone();
                self.quick_connect_selected = 0;
            }
            SshUiAction::UpdateHostDraftField(field, val) => {
                *self.host_draft.field_value_mut(*field) = val.clone();
                self.host_draft.validation_error = None;
            }
            SshUiAction::UpdateAuthInput(val) => {
                self.auth_input = val.clone();
                self.auth_error = None;
            }
            SshUiAction::ToggleAuthVisibility => {
                self.auth_secret_visible = !self.auth_secret_visible;
            }
            SshUiAction::FocusInput(target) => {
                self.focused_input = *target;
            }
            SshUiAction::SetHostDraftAuth(choice) => {
                self.host_draft.auth = *choice;
                self.host_draft.validation_error = None;
            }
            SshUiAction::ToggleHostDraftFavorite => {
                self.host_draft.favorite = !self.host_draft.favorite;
            }
            SshUiAction::SetHostDraftColorTag(tag) => {
                self.host_draft.color_tag = tag.clone();
            }
            SshUiAction::SelectQuickConnectIndex(idx) => {
                self.quick_connect_selected = *idx;
            }
            SshUiAction::SetHostDraftValidationError(msg) => {
                self.host_draft.validation_error = Some(msg.clone());
            }
            SshUiAction::SaveHostDraft(_)
            | SshUiAction::SubmitAuthResponse { .. }
            | SshUiAction::SubmitHostKeyDecision { .. }
            | SshUiAction::ConnectQuickTarget(_) => {
                self.close_modal();
            }
            _ => {}
        }
    }

    /// Routes a GPUI [`Keystroke`] to the currently focused text input or modal control.
    ///
    /// Returns `Some(SshUiAction)` when the keystroke produced an actionable UI update or
    /// submission, or `None` when no SSH UI input is currently focused (so the caller can
    /// forward the keystroke to the active terminal pane).
    pub fn handle_key_down(&mut self, keystroke: &Keystroke) -> Option<SshUiAction> {
        self.handle_key_down_with_profiles(keystroke, &[], &[])
    }

    /// Context-aware version of [`Self::handle_key_down`] that also resolves `Enter`,
    /// `Shift+Enter`, and `↑`/`↓` navigation across filtered Quick Connect profiles and commands.
    pub fn handle_key_down_with_profiles(
        &mut self,
        keystroke: &Keystroke,
        saved_profiles: &[SshProfile],
        imported_profiles: &[SshProfile],
    ) -> Option<SshUiAction> {
        let focus = self.focused_input?;
        let key = keystroke.key.as_str();
        let mods = &keystroke.modifiers;

        // Escape blurs or cancels
        if key == "escape" {
            return match focus {
                SshInputFocus::SidebarFilter => {
                    self.focused_input = None;
                    if !self.sidebar_filter.is_empty() {
                        self.sidebar_filter.clear();
                        Some(SshUiAction::UpdateSidebarFilter(String::new()))
                    } else {
                        Some(SshUiAction::FocusInput(None))
                    }
                }
                SshInputFocus::AuthSecret => {
                    let prompt_id = self.active_auth_prompt_id;
                    self.close_modal();
                    match prompt_id {
                        Some(id) => Some(SshUiAction::CancelAuthPrompt { prompt_id: id }),
                        None => Some(SshUiAction::CancelModal),
                    }
                }
                SshInputFocus::QuickConnect | SshInputFocus::HostDraft(_) => {
                    self.close_modal();
                    Some(SshUiAction::CancelModal)
                }
            };
        }

        // Quick Connect vertical list navigation & submission
        if focus == SshInputFocus::QuickConnect {
            let items = build_quick_connect_items(
                &self.quick_connect_input,
                saved_profiles,
                imported_profiles,
            );
            if key == "down" {
                if !items.is_empty() {
                    self.quick_connect_selected = (self.quick_connect_selected + 1) % items.len();
                    return Some(SshUiAction::SelectQuickConnectIndex(
                        self.quick_connect_selected,
                    ));
                }
                return None;
            }
            if key == "up" {
                if !items.is_empty() {
                    self.quick_connect_selected = if self.quick_connect_selected == 0 {
                        items.len() - 1
                    } else {
                        self.quick_connect_selected - 1
                    };
                    return Some(SshUiAction::SelectQuickConnectIndex(
                        self.quick_connect_selected,
                    ));
                }
                return None;
            }
            if key == "enter" {
                if let Some(selected) = items.get(self.quick_connect_selected).or_else(|| items.first()) {
                    let action = match selected {
                        QuickConnectItem::DirectTarget(target) => {
                            SshUiAction::ConnectQuickTarget(target.clone())
                        }
                        QuickConnectItem::Profile(p) => {
                            if mods.shift {
                                SshUiAction::ConnectProfileInSplit((**p).clone())
                            } else {
                                SshUiAction::ConnectProfile((**p).clone())
                            }
                        }
                        QuickConnectItem::Command(cmd) => SshUiAction::ExecuteQuickCommand(*cmd),
                    };
                    self.close_modal();
                    return Some(action);
                }
                let trimmed = self.quick_connect_input.trim().to_string();
                if !trimmed.is_empty() {
                    self.close_modal();
                    return Some(SshUiAction::ConnectQuickTarget(trimmed));
                }
                return None;
            }
        }

        // Host Editor Tab navigation & Enter submit
        if let SshInputFocus::HostDraft(current_field) = focus {
            if key == "tab" {
                let order = self.host_draft.ordered_fields();
                if let Some(pos) = order.iter().position(|&f| f == current_field) {
                    let next_pos = if mods.shift {
                        if pos == 0 { order.len() - 1 } else { pos - 1 }
                    } else {
                        (pos + 1) % order.len()
                    };
                    let next = SshInputFocus::HostDraft(order[next_pos]);
                    self.focused_input = Some(next);
                    return Some(SshUiAction::FocusInput(Some(next)));
                }
            }
            if key == "enter" {
                match self.host_draft.validate_and_build() {
                    Ok(profile) => {
                        self.close_modal();
                        return Some(SshUiAction::SaveHostDraft(profile));
                    }
                    Err(err) => {
                        self.host_draft.validation_error = Some(err);
                        return Some(SshUiAction::FocusInput(Some(focus)));
                    }
                }
            }
        }

        // Auth Prompt Enter submit
        if focus == SshInputFocus::AuthSecret && key == "enter" {
            if let Some(prompt_id) = self.active_auth_prompt_id {
                let secret = std::mem::take(&mut self.auth_input);
                self.close_modal();
                return Some(SshUiAction::SubmitAuthResponse { prompt_id, secret });
            }
            return None;
        }

        // Sidebar Filter Enter: quick connect if input looks like a host target
        if focus == SshInputFocus::SidebarFilter && key == "enter" {
            if let Some(target) = parse_quick_connect_target(&self.sidebar_filter) {
                return Some(SshUiAction::ConnectQuickTarget(target));
            }
            return None;
        }

        // Backspace / Clear-line editing
        let clear_line =
            (key == "backspace" && (mods.platform || mods.control)) || (key == "u" && mods.control);
        if clear_line {
            return self.mutate_focused_buffer(focus, |buf| {
                if buf.is_empty() {
                    false
                } else {
                    buf.clear();
                    true
                }
            });
        }

        if key == "backspace" {
            return self.mutate_focused_buffer(focus, |buf| buf.pop().is_some());
        }

        // Ignore shortcut combos with Cmd/Ctrl
        if mods.platform || mods.control {
            return None;
        }

        // Printable character insertion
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

        if let Some(text) = text_to_insert {
            // Port field accepts digits only (max 5 chars).
            if matches!(focus, SshInputFocus::HostDraft(HostDraftField::Port)) {
                let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
                if digits.is_empty() {
                    return None;
                }
                return self.mutate_focused_buffer(focus, |buf| {
                    let mut changed = false;
                    for ch in digits.chars() {
                        if buf.len() < 5 {
                            buf.push(ch);
                            changed = true;
                        }
                    }
                    changed
                });
            }

            return self.mutate_focused_buffer(focus, |buf| {
                buf.push_str(text);
                true
            });
        }

        None
    }

    fn mutate_focused_buffer(
        &mut self,
        focus: SshInputFocus,
        edit: impl FnOnce(&mut String) -> bool,
    ) -> Option<SshUiAction> {
        match focus {
            SshInputFocus::SidebarFilter => {
                if edit(&mut self.sidebar_filter) {
                    Some(SshUiAction::UpdateSidebarFilter(self.sidebar_filter.clone()))
                } else {
                    None
                }
            }
            SshInputFocus::QuickConnect => {
                if edit(&mut self.quick_connect_input) {
                    self.quick_connect_selected = 0;
                    Some(SshUiAction::UpdateQuickConnectInput(
                        self.quick_connect_input.clone(),
                    ))
                } else {
                    None
                }
            }
            SshInputFocus::HostDraft(field) => {
                let changed = edit(self.host_draft.field_value_mut(field));
                if changed {
                    self.host_draft.validation_error = None;
                    Some(SshUiAction::UpdateHostDraftField(
                        field,
                        self.host_draft.field_value(field).to_string(),
                    ))
                } else {
                    None
                }
            }
            SshInputFocus::AuthSecret => {
                if edit(&mut self.auth_input) {
                    self.auth_error = None;
                    Some(SshUiAction::UpdateAuthInput(self.auth_input.clone()))
                } else {
                    None
                }
            }
        }
    }
}

/// Items listed in the Quick Connect & Command Palette result list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickConnectItem {
    DirectTarget(String),
    Profile(Box<SshProfile>),
    Command(QuickCommand),
}

/// Parses a user-entered string into a clean `user@host[:port]` or `host[:port]` SSH target
/// when it looks like a direct SSH connection string (not a `>` command).
pub fn parse_quick_connect_target(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('>') {
        return None;
    }

    // Allow pasting `ssh user@host -p 2222` or `ssh user@host`
    if let Some(rest) = trimmed.strip_prefix("ssh ") {
        let rest = rest.trim();
        if rest.is_empty() {
            return None;
        }
        let mut target: Option<&str> = None;
        let mut port: Option<&str> = None;
        let mut iter = rest.split_whitespace();
        while let Some(tok) = iter.next() {
            if tok == "-p" {
                port = iter.next();
            } else if !tok.starts_with('-') && target.is_none() {
                target = Some(tok);
            }
        }
        if let Some(t) = target {
            if let Some(p) = port {
                return Some(format!("{t}:{p}"));
            }
            return Some(t.to_string());
        }
        return None;
    }

    // Reject whitespace inside raw target
    if trimmed.chars().any(char::is_whitespace) {
        return None;
    }

    // Plausible direct target: `user@host`, `host:port`, IP/hostname with dot, or `localhost`
    let has_at = trimmed.contains('@');
    let has_colon = trimmed.contains(':');
    let has_dot = trimmed.contains('.');
    if has_at || has_colon || has_dot || trimmed.eq_ignore_ascii_case("localhost") {
        // Ensure host part after `@` isn't empty
        if let Some((_, host_part)) = trimmed.split_once('@')
            && host_part.is_empty()
        {
            return None;
        }
        return Some(trimmed.to_string());
    }

    None
}

/// Returns `true` if `profile` matches the case-insensitive search query across
/// `name`, `host`, `username`, `group`, and `tags`.
pub fn profile_matches_query(profile: &SshProfile, query: &str) -> bool {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    if profile.name.to_ascii_lowercase().contains(&q)
        || profile.host.to_ascii_lowercase().contains(&q)
        || profile.username.to_ascii_lowercase().contains(&q)
        || profile.display_address().to_ascii_lowercase().contains(&q)
    {
        return true;
    }
    if let Some(g) = &profile.group
        && g.to_ascii_lowercase().contains(&q)
    {
        return true;
    }
    profile
        .tags
        .iter()
        .any(|t| t.to_ascii_lowercase().contains(&q))
}

/// Computes the ranked list of items shown inside the Quick Connect & Command Palette.
pub fn build_quick_connect_items(
    query: &str,
    saved_profiles: &[SshProfile],
    imported_profiles: &[SshProfile],
) -> Vec<QuickConnectItem> {
    let trimmed = query.trim();
    let command_only = trimmed.starts_with('>');
    let cmd_query = trimmed
        .strip_prefix('>')
        .unwrap_or(trimmed)
        .trim()
        .to_ascii_lowercase();

    let mut items = Vec::new();

    // 1. Direct SSH target action when input parses cleanly as user@host[:port]
    if !command_only {
        if let Some(target) = parse_quick_connect_target(trimmed) {
            items.push(QuickConnectItem::DirectTarget(target));
        }

        // 2. Saved + imported profiles (favorites first, then saved, then imported)
        let mut matched: Vec<&SshProfile> = saved_profiles
            .iter()
            .chain(imported_profiles.iter())
            .filter(|p| profile_matches_query(p, trimmed))
            .collect();
        matched.sort_by_key(|p| {
            (
                !p.favorite,
                p.source != SshProfileSource::UserSaved,
                p.name.to_ascii_lowercase(),
            )
        });
        for p in matched {
            items.push(QuickConnectItem::Profile(Box::new(p.clone())));
        }
    }

    // 3. Built-in quick commands
    for cmd in QuickCommand::ALL {
        if cmd_query.is_empty()
            || cmd.label().to_ascii_lowercase().contains(&cmd_query)
            || cmd.description().to_ascii_lowercase().contains(&cmd_query)
        {
            items.push(QuickConnectItem::Command(cmd));
        }
    }

    items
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
    fn quick_connect_target_parsing() {
        assert_eq!(
            parse_quick_connect_target("ubuntu@10.0.1.42"),
            Some("ubuntu@10.0.1.42".to_string())
        );
        assert_eq!(
            parse_quick_connect_target("admin@prod.example.com:2222"),
            Some("admin@prod.example.com:2222".to_string())
        );
        assert_eq!(
            parse_quick_connect_target("ssh root@192.168.1.5 -p 2200"),
            Some("root@192.168.1.5:2200".to_string())
        );
        assert_eq!(parse_quick_connect_target(">split"), None);
        assert_eq!(parse_quick_connect_target("user@"), None);
        assert_eq!(parse_quick_connect_target("prod"), None);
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
    fn keyboard_routing_for_auth_and_quick_connect() {
        let mut ui = SshUiState::new();
        ui.open_auth_prompt(42, false);

        assert_eq!(
            ui.handle_key_down(&ks("p", Some("p"))),
            Some(SshUiAction::UpdateAuthInput("p".into()))
        );
        assert_eq!(
            ui.handle_key_down(&ks("w", Some("w"))),
            Some(SshUiAction::UpdateAuthInput("pw".into()))
        );
        assert_eq!(
            ui.handle_key_down(&ks("backspace", None)),
            Some(SshUiAction::UpdateAuthInput("p".into()))
        );
        assert_eq!(
            ui.handle_key_down(&ks("enter", None)),
            Some(SshUiAction::SubmitAuthResponse {
                prompt_id: 42,
                secret: "p".into(),
            })
        );

        ui.open_quick_connect();
        ui.quick_connect_input = "root@example.com".into();
        assert_eq!(
            ui.handle_key_down(&ks("enter", None)),
            Some(SshUiAction::ConnectQuickTarget("root@example.com".into()))
        );
    }

    #[test]
    fn quick_connect_command_mode_filters_only_commands() {
        let p = SshProfile::new("prod-api", "10.0.1.42", "ubuntu");
        let items = build_quick_connect_items(">split", &[p], &[]);
        assert_eq!(
            items,
            vec![
                QuickConnectItem::Command(QuickCommand::SplitRight),
                QuickConnectItem::Command(QuickCommand::SplitDown),
            ]
        );
    }
}
