//! Root application state: tabs, split layouts, active sessions, SSH profiles,
//! pending interactive prompts, and modal/sidebar visibility.

use pawsh_config::{AppConfig, ConfigStore, ThemeRegistry};
use pawsh_core::{
    AuthPrompt, ConnectionState, ConnectionTarget, HostKeyPrompt, LayoutNode, PaneId, SessionId,
    SshProfile, TabId, TerminalSize, TerminalSnapshot,
};
use std::collections::HashMap;

/// Runtime metadata and latest render snapshot for a single session.
#[derive(Clone, Debug)]
pub struct SessionViewState {
    pub id: SessionId,
    pub target: ConnectionTarget,
    pub title: String,
    pub connection_state: ConnectionState,
    pub snapshot: TerminalSnapshot,
}

impl SessionViewState {
    pub fn new(id: SessionId, target: ConnectionTarget, size: TerminalSize) -> Self {
        let title = target.display_label();
        Self {
            id,
            target,
            title,
            connection_state: ConnectionState::Connecting,
            snapshot: TerminalSnapshot::blank(size),
        }
    }
}

/// Workspace tab holding a recursive [`LayoutNode`] of terminal panes.
#[derive(Clone, Debug)]
pub struct WorkspaceTab {
    pub id: TabId,
    pub title: String,
    pub layout: LayoutNode,
    pub focused_pane: PaneId,
}

impl WorkspaceTab {
    pub fn single_pane(title: impl Into<String>, pane_id: PaneId, session_id: SessionId) -> Self {
        Self {
            id: TabId::new(),
            title: title.into(),
            layout: LayoutNode::leaf(pane_id, session_id),
            focused_pane: pane_id,
        }
    }
}

/// Active overlay / modal state displayed above the workspace chrome.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ActiveModal {
    #[default]
    None,
    QuickConnect,
    Settings,
    HostEditor {
        editing_profile_id: Option<String>,
    },
    HostKeyPrompt(HostKeyPrompt),
    AuthPrompt(AuthPrompt),
}

/// Shared application state stored inside the root GPUI entity.
pub struct PawshState {
    pub config_store: ConfigStore,
    pub config: AppConfig,
    pub themes: ThemeRegistry,
    pub tabs: Vec<WorkspaceTab>,
    pub active_tab: TabId,
    pub sessions: HashMap<SessionId, SessionViewState>,
    pub imported_ssh_profiles: Vec<SshProfile>,
    pub sidebar_open: bool,
    pub active_modal: ActiveModal,
}

impl PawshState {
    /// Initializes workspace state from disk configuration and seeds an initial local tab.
    pub fn bootstrap() -> Self {
        let config_store = ConfigStore::default_location();
        let config = config_store.load_config().unwrap_or_default();
        let themes = config_store.load_theme_registry().unwrap_or_default();
        let sidebar_open = config.sidebar_open;

        let initial_session_id = SessionId::new();
        let initial_pane_id = PaneId::new();
        let initial_target = ConnectionTarget::local_default();
        let initial_session = SessionViewState::new(
            initial_session_id,
            initial_target,
            TerminalSize::default(),
        );
        let initial_tab =
            WorkspaceTab::single_pane("Local Shell", initial_pane_id, initial_session_id);
        let active_tab = initial_tab.id;

        let mut sessions = HashMap::new();
        sessions.insert(initial_session_id, initial_session);

        Self {
            config_store,
            config,
            themes,
            tabs: vec![initial_tab],
            active_tab,
            sessions,
            imported_ssh_profiles: Vec::new(),
            sidebar_open,
            active_modal: ActiveModal::None,
        }
    }

    pub fn active_tab_ref(&self) -> Option<&WorkspaceTab> {
        self.tabs.iter().find(|t| t.id == self.active_tab)
    }

    pub fn active_session(&self) -> Option<&SessionViewState> {
        let tab = self.active_tab_ref()?;
        let session_id = tab.layout.session_for_pane(tab.focused_pane)?;
        self.sessions.get(&session_id)
    }
}
