//! Root application state: tabs, split layouts, active sessions, SSH profiles,
//! interactive UI view state (`SshUiState`, `SettingsUiState`), and modal visibility.

use crate::settings::SettingsUiState;
use crate::ssh_ui::SshUiState;
use pawsh_config::{AppConfig, BackdropMode, ConfigStore, ThemeRegistry};
use pawsh_core::{
    AuthPrompt, ConnectionState, ConnectionTarget, HostKeyPrompt, LayoutNode, LocalShellConfig,
    PaneId, SessionId, SshProfile, TabId, TerminalSize, TerminalSnapshot,
};
use pawsh_ssh::SshConfigLoader;
use std::collections::HashMap;

/// Startup CLI overrides parsed from command-line flags (`--theme`, `--open-settings`, etc.).
#[derive(Clone, Debug, Default)]
pub struct LaunchOptions {
    pub theme_override: Option<String>,
    pub backdrop_override: Option<BackdropMode>,
    pub opacity_override: Option<f32>,
    pub open_settings: bool,
    pub settings_tab: Option<crate::settings::SettingsTab>,
    pub open_sidebar: Option<bool>,
    pub open_quick_connect: bool,
    pub initial_command: Option<String>,
}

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
    pub ssh_ui: SshUiState,
    pub settings_ui: SettingsUiState,
    pub zoomed_pane: Option<PaneId>,
    pub base_font_size: f32,
}

impl PawshState {
    /// Initializes workspace state from disk configuration, loads `~/.ssh/config`,
    /// applies CLI launch overrides, and seeds the initial local shell tab.
    pub fn bootstrap_with_options(opts: &LaunchOptions) -> Self {
        let config_store = ConfigStore::default_location();
        let (mut config, themes) = config_store
            .load_all()
            .unwrap_or_else(|_| (AppConfig::default(), ThemeRegistry::with_builtins()));

        // Apply optional non-destructive CLI launch overrides (great for testing & screenshots).
        if let Some(theme_id) = &opts.theme_override {
            if let Some(found) = themes.get(theme_id) {
                config.active_theme = found.id.clone();
                if opts.opacity_override.is_none() {
                    config.acrylic.window_opacity = found.default_window_opacity;
                    config.acrylic.chrome_opacity = found.default_chrome_opacity;
                }
            } else {
                tracing::warn!(theme_id, "requested --theme not found in registry");
            }
        }
        if let Some(mode) = opts.backdrop_override {
            config.acrylic.backdrop_mode = mode;
        }
        if let Some(opacity) = opts.opacity_override {
            config.acrylic.window_opacity = opacity.clamp(0.45, 1.0);
        }

        let sidebar_open = opts.open_sidebar.unwrap_or(config.sidebar_open);
        let active_theme = themes.get_or_default(&config.active_theme);
        let mut settings_ui =
            SettingsUiState::synced_with(&active_theme, &config.terminal.font_family);
        settings_ui.bold_as_bright = config.terminal.bold_as_bright;
        if let Some(tab) = opts.settings_tab {
            settings_ui.active_tab = tab;
        }

        let mut ssh_ui = SshUiState::new();
        let active_modal = if opts.open_quick_connect {
            ssh_ui.open_quick_connect();
            ActiveModal::QuickConnect
        } else if opts.open_settings {
            ActiveModal::Settings
        } else {
            ActiveModal::None
        };

        let imported_ssh_profiles = match SshConfigLoader::load_default() {
            Ok(profiles) => profiles,
            Err(err) => {
                tracing::debug!(%err, "unable to load ~/.ssh/config");
                Vec::new()
            }
        };

        let base_font_size = config.terminal.font_size;

        let initial_session_id = SessionId::new();
        let initial_pane_id = PaneId::new();
        let initial_target = Self::default_local_target(&config);
        let initial_session = SessionViewState::new(
            initial_session_id,
            initial_target.clone(),
            TerminalSize::default(),
        );
        let initial_tab = WorkspaceTab::single_pane(
            initial_target.display_label(),
            initial_pane_id,
            initial_session_id,
        );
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
            imported_ssh_profiles,
            sidebar_open,
            active_modal,
            ssh_ui,
            settings_ui,
            zoomed_pane: None,
            base_font_size,
        }
    }

    /// Initializes workspace state with default launch options.
    pub fn bootstrap() -> Self {
        Self::bootstrap_with_options(&LaunchOptions::default())
    }

    /// Builds a [`ConnectionTarget::LocalShell`] honoring `config.terminal.default_shell`.
    pub fn default_local_target(config: &AppConfig) -> ConnectionTarget {
        ConnectionTarget::LocalShell(LocalShellConfig {
            program: config.terminal.default_shell.clone(),
            args: Vec::new(),
            working_dir: dirs::home_dir(),
            env: Default::default(),
        })
    }

    /// Materializes saved `SshHostConfig` records as [`SshProfile`] items for sidebar & palette UI.
    pub fn saved_ssh_profiles(&self) -> Vec<SshProfile> {
        self.config.ssh_hosts.iter().map(SshProfile::from).collect()
    }

    pub fn active_tab_ref(&self) -> Option<&WorkspaceTab> {
        self.tabs.iter().find(|t| t.id == self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut WorkspaceTab> {
        let active = self.active_tab;
        self.tabs.iter_mut().find(|t| t.id == active)
    }

    pub fn active_pane_and_session(&self) -> Option<(PaneId, SessionId)> {
        let tab = self.active_tab_ref()?;
        let sid = tab.layout.session_for_pane(tab.focused_pane)?;
        Some((tab.focused_pane, sid))
    }

    pub fn active_session(&self) -> Option<&SessionViewState> {
        let (_, session_id) = self.active_pane_and_session()?;
        self.sessions.get(&session_id)
    }

    pub fn active_session_mut(&mut self) -> Option<&mut SessionViewState> {
        let (_, session_id) = self.active_pane_and_session()?;
        self.sessions.get_mut(&session_id)
    }

    /// Returns a zoom percentage readout (e.g. `Some(115)`) only when zoomed away from base size.
    pub fn font_zoom_percent(&self) -> Option<u16> {
        let diff = (self.config.terminal.font_size - self.base_font_size).abs();
        if diff < 0.05 {
            None
        } else {
            let pct = ((self.config.terminal.font_size / self.base_font_size.max(1.0)) * 100.0)
                .round() as u16;
            Some(pct)
        }
    }
}
