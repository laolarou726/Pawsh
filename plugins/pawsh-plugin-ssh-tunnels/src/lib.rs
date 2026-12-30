//! SSH Tunnels (-L / -R / -D) management plugin (`pawsh.ssh_tunnels`) for Pawsh.
//!
//! Provides a full-tab workspace view for Local (`-L`), Remote (`-R`), and Dynamic SOCKS5 (`-D`)
//! SSH port forwards powered by `pawsh_ssh::TunnelManager`, with:
//! - One-click Enable / Disable automatically sharing live SSH sessions from `SshSessionRegistry`
//!   or dialing standalone via `SshClient::connect`
//! - Live 1-second atomic traffic statistics (TX/RX totals, TX/RX bytes/sec, active/total conns)
//! - Proactive local port conflict detection (`probe_local_port_conflict`) with one-click
//!   `"Switch to :NNNN"` quick-fix suggestions
//! - One-click import of `LocalForward` / `RemoteForward` / `DynamicForward` rules from
//!   `~/.ssh/config` and saved SSH profiles
//! - Complete English (`en`) and Simplified Chinese (`zh-CN`) localization

pub mod i18n;
pub mod page;
pub mod quick_templates;
pub mod state;

pub use i18n::{
    SSH_TUNNELS_BUNDLE_EN, SSH_TUNNELS_BUNDLE_ZH_CN, SSH_TUNNELS_BUNDLES, SshTunnelsCmdKey,
    SshTunnelsKey,
};
pub use quick_templates::{
    CMD_QUICK_CUSTOM, CMD_QUICK_MONGODB, CMD_QUICK_MYSQL, CMD_QUICK_POSTGRES, CMD_QUICK_REDIS,
    QuickForwardDraft, QuickForwardField, QuickPortTemplateKind, QuickTunnelSnapshot,
    QuickTunnelToast,
};
pub use state::{
    PageNoticeBanner, TunnelAggregateStats, TunnelDraftField, TunnelEditorDraft, TunnelFilter,
    TunnelModeChoice, TunnelTrafficView, TunnelsPluginConfig, TunnelsSharedState, TunnelsUiState,
    format_endpoint_diagram, load_saved_ssh_profiles_from_config_root,
};

use gpui_kit::{AnyElement, App, ClipboardItem, Keystroke, Task, Window};
use pawsh_core::{ConnectionState, PluginId, SessionId};
use pawsh_plugin_api::{
    CommandId, CommandSpec, HookFlags, HostAction, HostEvent, PawshPlugin, PluginActivateContext,
    PluginCapabilities, PluginCategory, PluginDeactivateContext, PluginInitContext, PluginManifest,
    PluginResult, SettingsSearchItem, SettingsTabDescriptor, StatusAlign, TitlebarButtonDescriptor,
    TitlebarSlot,
};
use pawsh_ssh::{ProfileId, TunnelId};
use pawsh_ui::{HostActionSink, IconName, UiPlugin, WorkspaceRenderView};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;

/// Canonical plugin identifier for Pawsh's SSH Tunnels plugin.
pub const PLUGIN_ID: &str = "pawsh.ssh_tunnels";

/// Workspace view identifier rendered via `UiPlugin::render_workspace_view`.
pub const VIEW_TUNNELS: &str = "tunnels";

/// Preferences drawer tab slug contributed by `pawsh.ssh_tunnels`.
pub const TAB_TUNNELS: &str = "ssh_tunnels";

pub const CMD_OPEN_TUNNELS: &str = "pawsh.ssh_tunnels.open";
pub const CMD_STOP_ALL: &str = "pawsh.ssh_tunnels.stop_all";
pub const CMD_IMPORT_CONFIG: &str = "pawsh.ssh_tunnels.import_config";

const CAPABILITIES: PluginCapabilities = PluginCapabilities::WORKSPACE_VIEW
    .union(PluginCapabilities::TITLEBAR_UI)
    .union(PluginCapabilities::STATUS_BAR_UI)
    .union(PluginCapabilities::COMMANDS)
    .union(PluginCapabilities::SETTINGS_UI)
    .union(PluginCapabilities::SESSION_HOOKS)
    .union(PluginCapabilities::CONFIG_STORAGE)
    .union(PluginCapabilities::SERVICES);

/// Plugin-private UI mutation messages dispatched via `HostAction::PluginMessage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TunnelsUiMsg {
    SetFilter(TunnelFilter),
    ToggleTunnel {
        id: TunnelId,
        bound_session: Option<SessionId>,
    },
    StopAll,
    DeleteTunnel(TunnelId),
    ApplySuggestedPort {
        id: TunnelId,
        port: u16,
    },
    ImportSshConfig,
    ReprobeConflicts,
    StartCreate(TunnelModeChoice),
    StartEdit(TunnelId),
    CancelDraft,
    SaveDraft,
    DraftSetMode(TunnelModeChoice),
    DraftSelectProfile(ProfileId),
    DraftFocusField(TunnelDraftField),
    DraftSetSelection {
        field: TunnelDraftField,
        anchor: Option<usize>,
        cursor: usize,
    },
    DraftToggleAutoStart,
    SetAutoStartOnConnect(bool),
    SetProactiveConflictProbe(bool),
    SetShowStatusSegment(bool),
    SetStatsIntervalMs(u64),
    DismissBanner,
    // Quick DB / Generic Port Forward Templates
    QuickSelectHost(String),
    QuickToggleCustom,
    QuickOpenCustom,
    QuickFocusField(QuickForwardField),
    QuickSetSelection {
        field: QuickForwardField,
        anchor: Option<usize>,
        cursor: usize,
    },
    QuickLaunchTemplate(QuickPortTemplateKind),
    QuickStopTunnel(String),
    QuickCopyEndpoint(String),
    QuickDismissToast,
}

/// Constructs the paired domain ([`PawshPlugin`]) and GPUI UI ([`UiPlugin`]) instances for
/// `pawsh.ssh_tunnels` sharing a single thread-safe [`TunnelsSharedState`].
pub fn create_plugin() -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    let shared = Arc::new(TunnelsSharedState::new());
    create_plugin_with_shared(shared)
}

/// Constructs the paired plugins backed by an explicit [`TunnelsSharedState`] (for testing).
pub fn create_plugin_with_shared(
    shared: Arc<TunnelsSharedState>,
) -> (Box<dyn PawshPlugin>, Box<dyn UiPlugin>) {
    (
        Box::new(SshTunnelsPlugin::with_shared(Arc::clone(&shared))),
        Box::new(SshTunnelsUiPlugin::with_shared(shared)),
    )
}

/// Zero-UI domain plugin owning manifest, commands, i18n bundles, lifecycle hooks, and background sampler.
pub struct SshTunnelsPlugin {
    shared: Arc<TunnelsSharedState>,
}

impl Default for SshTunnelsPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl SshTunnelsPlugin {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(TunnelsSharedState::new()),
        }
    }

    pub fn with_shared(shared: Arc<TunnelsSharedState>) -> Self {
        Self { shared }
    }

    pub fn shared(&self) -> &Arc<TunnelsSharedState> {
        &self.shared
    }
}

impl PawshPlugin for SshTunnelsPlugin {
    fn manifest(&self) -> PluginManifest {
        PluginManifest {
            id: PluginId::from(PLUGIN_ID),
            name: "SSH Tunnels",
            version: env!("CARGO_PKG_VERSION"),
            description: "Manage Local (-L), Remote (-R), and Dynamic SOCKS5 (-D) SSH port forwards with live traffic counters and port conflict hints",
            author: "Pawsh",
            category: PluginCategory::Transport,
            capabilities: CAPABILITIES,
            optional_dependencies: &["pawsh.ssh", "pawsh.status_bar"],
            enabled_by_default: true,
        }
    }

    fn init(&mut self, ctx: &mut PluginInitContext<'_>) -> PluginResult<()> {
        ctx.register_translations(SSH_TUNNELS_BUNDLES);
        Ok(())
    }

    fn activate(&mut self, ctx: &mut PluginActivateContext<'_>) -> PluginResult<()> {
        self.shared.set_config_root(ctx.config_root().to_path_buf());
        self.shared
            .set_config(TunnelsPluginConfig::from_toml(ctx.raw_config()));
        self.shared.sync_services(ctx.services());

        let i18n = pawsh_core::global_i18n();
        let cat_network = i18n.msg(SshTunnelsCmdKey::CategoryNetwork).into_owned();
        ctx.register_command(
            CommandSpec::new(
                CMD_OPEN_TUNNELS,
                PLUGIN_ID,
                i18n.msg(SshTunnelsCmdKey::OpenTitle).into_owned(),
            )
            .with_description(i18n.msg(SshTunnelsCmdKey::OpenDesc).into_owned())
            .with_category(cat_network.clone())
            .with_icon(IconName::Route.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_STOP_ALL,
                PLUGIN_ID,
                i18n.msg(SshTunnelsCmdKey::StopAllTitle).into_owned(),
            )
            .with_description(i18n.msg(SshTunnelsCmdKey::StopAllDesc).into_owned())
            .with_category(cat_network.clone())
            .with_icon(IconName::Square.asset_path()),
        )?;
        ctx.register_command(
            CommandSpec::new(
                CMD_IMPORT_CONFIG,
                PLUGIN_ID,
                i18n.msg(SshTunnelsCmdKey::ImportConfigTitle).into_owned(),
            )
            .with_description(i18n.msg(SshTunnelsCmdKey::ImportConfigDesc).into_owned())
            .with_category(cat_network.clone())
            .with_icon(IconName::FileInput.asset_path()),
        )?;

        for kind in QuickPortTemplateKind::ALL {
            ctx.register_command(
                CommandSpec::new(
                    kind.command_id(),
                    PLUGIN_ID,
                    i18n.msg(kind.cmd_title_key()).into_owned(),
                )
                .with_description(i18n.msg(kind.cmd_desc_key()).into_owned())
                .with_category(cat_network.clone())
                .with_icon(IconName::Zap.asset_path()),
            )?;
        }

        ctx.subscribe_hooks(
            HookFlags::ON_SESSION_OPENED
                | HookFlags::ON_SESSION_CLOSED
                | HookFlags::ON_STATE_CHANGED
                | HookFlags::ON_LOCALE_CHANGED,
        )?;

        self.shared.start_sampler();
        Ok(())
    }

    fn deactivate(&mut self, _ctx: &mut PluginDeactivateContext) -> PluginResult<()> {
        self.shared.stop_all_and_shutdown();
        Ok(())
    }

    fn on_config_changed(&mut self, config: &toml::Value) {
        self.shared
            .set_config(TunnelsPluginConfig::from_toml(Some(config)));
        self.shared.sample_once();
    }

    fn on_host_event(&mut self, event: &HostEvent) -> Vec<HostAction> {
        match event {
            HostEvent::SessionStateChanged {
                session_id,
                state: ConnectionState::Connected,
            } => {
                self.shared.handle_session_connected(*session_id);
            }
            HostEvent::SessionClosed { session_id } => {
                self.shared.handle_session_closed(*session_id);
            }
            HostEvent::SessionOpened { .. } => {
                self.shared.refresh_known_profiles_async();
            }
            _ => {}
        }
        Vec::new()
    }

    fn shutdown(&mut self) -> PluginResult<()> {
        self.shared.stop_all_and_shutdown();
        Ok(())
    }
}

/// GPUI 0.3 UI companion plugin rendering the SSH Tunnels page, titlebar button, status segment,
/// and Preferences tab.
pub struct SshTunnelsUiPlugin {
    shared: Arc<TunnelsSharedState>,
    ui: TunnelsUiState,
    ui_refresh_task: Option<Task<()>>,
}

impl Default for SshTunnelsUiPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl SshTunnelsUiPlugin {
    pub fn new() -> Self {
        Self {
            shared: Arc::new(TunnelsSharedState::new()),
            ui: TunnelsUiState::default(),
            ui_refresh_task: None,
        }
    }

    pub fn with_shared(shared: Arc<TunnelsSharedState>) -> Self {
        Self {
            shared,
            ui: TunnelsUiState::default(),
            ui_refresh_task: None,
        }
    }

    pub fn shared(&self) -> &Arc<TunnelsSharedState> {
        &self.shared
    }

    pub fn ui_state(&self) -> &TunnelsUiState {
        &self.ui
    }

    /// Pure UI message handler callable directly in headless unit tests.
    pub fn apply_message(&mut self, msg: TunnelsUiMsg) -> Vec<HostAction> {
        match msg {
            TunnelsUiMsg::SetFilter(filter) => {
                self.ui.filter = filter;
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::ToggleTunnel { id, bound_session } => {
                self.shared.toggle_tunnel_async(id, bound_session);
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::StopAll => {
                self.shared.stop_all_async();
                self.ui.banner = Some(PageNoticeBanner {
                    message: pawsh_core::global_i18n()
                        .msg(SshTunnelsKey::NoticeStoppedAll)
                        .into_owned(),
                    is_error: false,
                });
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::DeleteTunnel(id) => {
                self.shared.stop_tunnel_async(id.clone());
                let (removed, next_cfg) = self.shared.delete_tunnel(&id);
                if let Some(ref draft) = self.ui.draft
                    && draft.editing_id.as_ref() == Some(&id)
                {
                    self.ui.closing_draft = self.ui.draft.take();
                }
                if removed {
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, next_cfg.to_toml())
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            TunnelsUiMsg::ApplySuggestedPort { id, port } => {
                if let Some(next_cfg) = self.shared.apply_suggested_port(&id, port) {
                    self.ui.banner = Some(PageNoticeBanner {
                        message: pawsh_core::global_i18n()
                            .fmt(SshTunnelsKey::notice_port_switched(port)),
                        is_error: false,
                    });
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, next_cfg.to_toml())
                } else {
                    vec![HostAction::NotifyPluginUi]
                }
            }
            TunnelsUiMsg::ImportSshConfig => {
                let (imported, next_cfg) = self.shared.import_tunnels_from_ssh_sources();
                if imported > 0 {
                    self.ui.banner = Some(PageNoticeBanner {
                        message: pawsh_core::global_i18n()
                            .fmt(SshTunnelsKey::notice_imported(imported)),
                        is_error: false,
                    });
                    HostAction::save_plugin_config_and_notify(PLUGIN_ID, next_cfg.to_toml())
                } else {
                    self.ui.banner = Some(PageNoticeBanner {
                        message: pawsh_core::global_i18n()
                            .msg(SshTunnelsKey::NoticeImportNone)
                            .into_owned(),
                        is_error: false,
                    });
                    vec![HostAction::NotifyPluginUi]
                }
            }
            TunnelsUiMsg::ReprobeConflicts => {
                self.shared.refresh_known_profiles_async();
                self.shared.sample_once();
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::StartCreate(mode) => {
                self.shared.refresh_known_profiles_async();
                self.ui.quick.focused_field = None;
                let default_profile = self.shared.known_profiles().first().map(|p| p.id.clone());
                self.ui.closing_draft = None;
                self.ui.draft = Some(TunnelEditorDraft::new_for_mode(mode, default_profile));
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::StartEdit(id) => {
                self.shared.refresh_known_profiles_async();
                self.ui.quick.focused_field = None;
                let cfg = self.shared.config();
                if let Some(existing) = cfg.tunnels.iter().find(|t| t.id == id) {
                    self.ui.closing_draft = None;
                    self.ui.draft = Some(TunnelEditorDraft::from_config(existing));
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::CancelDraft => {
                if let Some(mut closing) = self.ui.draft.take() {
                    closing.focused_field = None;
                    self.ui.closing_draft = Some(closing);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::SaveDraft => {
                let Some(ref mut draft) = self.ui.draft else {
                    return Vec::new();
                };
                match draft.build_config() {
                    Ok(tunnel_cfg) => {
                        let editing_id = tunnel_cfg.id.clone();
                        let was_running = self.shared.manager().is_running(&editing_id);
                        if was_running {
                            self.shared.stop_tunnel_async(editing_id);
                        }
                        let next_cfg = self.shared.upsert_tunnel(tunnel_cfg);
                        if let Some(mut closing) = self.ui.draft.take() {
                            closing.focused_field = None;
                            self.ui.closing_draft = Some(closing);
                        }
                        HostAction::save_plugin_config_and_notify(PLUGIN_ID, next_cfg.to_toml())
                    }
                    Err(err_key) => {
                        draft.validation_error = Some(err_key.to_string());
                        vec![HostAction::NotifyPluginUi]
                    }
                }
            }
            TunnelsUiMsg::DraftSetMode(mode) => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.set_mode(mode);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::DraftSelectProfile(profile_id) => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.profile_id = Some(profile_id);
                    draft.validation_error = None;
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::DraftFocusField(field) => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.focused_field = Some(field);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::DraftSetSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.set_field_selection(field, anchor, cursor);
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::DraftToggleAutoStart => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.auto_start = !draft.auto_start;
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::SetAutoStartOnConnect(enabled) => {
                let next = self
                    .shared
                    .update_config(|c| c.auto_start_on_session_connect = enabled);
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, next.to_toml())
            }
            TunnelsUiMsg::SetProactiveConflictProbe(enabled) => {
                let next = self
                    .shared
                    .update_config(|c| c.proactive_conflict_probe = enabled);
                self.shared.sample_once();
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, next.to_toml())
            }
            TunnelsUiMsg::SetShowStatusSegment(enabled) => {
                let next = self
                    .shared
                    .update_config(|c| c.show_status_segment = enabled);
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, next.to_toml())
            }
            TunnelsUiMsg::SetStatsIntervalMs(ms) => {
                let next = self.shared.update_config(|c| c.stats_interval_ms = ms);
                HostAction::save_plugin_config_and_notify(PLUGIN_ID, next.to_toml())
            }
            TunnelsUiMsg::DismissBanner => {
                self.ui.banner = None;
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickSelectHost(host_id) => {
                self.ui.quick.selected_ssh_host_id = Some(host_id);
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickToggleCustom => {
                self.ui.quick.custom_expanded = !self.ui.quick.custom_expanded;
                if self.ui.quick.custom_expanded {
                    self.ui.quick.focused_field = Some(QuickForwardField::RemotePort);
                } else {
                    self.ui.quick.focused_field = None;
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickOpenCustom => {
                self.ui.quick.custom_expanded = true;
                self.ui.quick.focused_field = Some(QuickForwardField::RemotePort);
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickFocusField(field) => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.focused_field = None;
                }
                self.ui.quick.focused_field = Some(field);
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickSetSelection {
                field,
                anchor,
                cursor,
            } => {
                if let Some(ref mut draft) = self.ui.draft {
                    draft.focused_field = None;
                }
                self.ui.quick.set_field_selection(field, anchor, cursor);
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickLaunchTemplate(kind) => {
                match self.ui.quick.resolve_target(kind) {
                    Ok((remote_host, remote_port)) => {
                        self.shared.launch_quick_template_async(
                            kind,
                            self.ui.quick.selected_ssh_host_id.as_deref(),
                            &remote_host,
                            remote_port,
                        );
                    }
                    Err(err_key) => {
                        let loc = pawsh_core::current_locale();
                        self.shared.set_quick_toast(Some(QuickTunnelToast {
                            title: SshTunnelsKey::QuickToastErrorTitle.resolve(loc).to_string(),
                            message: err_key.resolve(loc).to_string(),
                            copy_endpoint: None,
                            is_error: true,
                        }));
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickStopTunnel(id) => {
                self.shared.stop_quick_tunnel(&id);
                vec![HostAction::NotifyPluginUi]
            }
            TunnelsUiMsg::QuickCopyEndpoint(endpoint) => {
                let loc = pawsh_core::current_locale();
                self.shared.set_quick_toast(Some(QuickTunnelToast {
                    title: SshTunnelsKey::QuickToastCopiedTitle
                        .resolve(loc)
                        .to_string(),
                    message: SshTunnelsKey::quick_toast_copied_body(&endpoint).format_static(loc),
                    copy_endpoint: Some(endpoint.clone()),
                    is_error: false,
                }));
                vec![
                    HostAction::WriteClipboard(endpoint),
                    HostAction::NotifyPluginUi,
                ]
            }
            TunnelsUiMsg::QuickDismissToast => {
                self.shared.set_quick_toast(None);
                vec![HostAction::NotifyPluginUi]
            }
        }
    }

    /// Pure command dispatcher callable directly in headless unit tests.
    pub fn dispatch_command(
        &mut self,
        command_id: &CommandId,
        active_session: Option<SessionId>,
    ) -> Vec<HostAction> {
        match command_id.as_str() {
            CMD_OPEN_TUNNELS => vec![HostAction::OpenPluginTab {
                plugin_id: PluginId::from(PLUGIN_ID),
                view_id: VIEW_TUNNELS.to_string(),
                title: pawsh_core::global_i18n()
                    .msg(SshTunnelsKey::Title)
                    .into_owned(),
                icon_path: Some(IconName::Route.asset_path().to_string()),
                bound_session: active_session,
            }],
            CMD_STOP_ALL => self.apply_message(TunnelsUiMsg::StopAll),
            CMD_IMPORT_CONFIG => self.apply_message(TunnelsUiMsg::ImportSshConfig),
            CMD_QUICK_POSTGRES => {
                self.dispatch_quick_command(QuickPortTemplateKind::Postgres, active_session)
            }
            CMD_QUICK_MYSQL => {
                self.dispatch_quick_command(QuickPortTemplateKind::MySql, active_session)
            }
            CMD_QUICK_REDIS => {
                self.dispatch_quick_command(QuickPortTemplateKind::Redis, active_session)
            }
            CMD_QUICK_MONGODB => {
                self.dispatch_quick_command(QuickPortTemplateKind::MongoDb, active_session)
            }
            CMD_QUICK_CUSTOM => {
                self.dispatch_quick_command(QuickPortTemplateKind::Custom, active_session)
            }
            _ => Vec::new(),
        }
    }

    fn dispatch_quick_command(
        &mut self,
        kind: QuickPortTemplateKind,
        active_session: Option<SessionId>,
    ) -> Vec<HostAction> {
        let mut actions = vec![HostAction::OpenPluginTab {
            plugin_id: PluginId::from(PLUGIN_ID),
            view_id: VIEW_TUNNELS.to_string(),
            title: pawsh_core::global_i18n()
                .msg(SshTunnelsKey::Title)
                .into_owned(),
            icon_path: Some(IconName::Route.asset_path().to_string()),
            bound_session: active_session,
        }];
        // Prefer the active SSH session's host when invoking a quick template from Command Palette.
        if let Some(sid) = active_session
            && let Some(live) = self.shared.session_registry().get(sid)
        {
            self.ui.quick.selected_ssh_host_id = Some(live.profile().id.as_str().to_string());
        }
        if kind == QuickPortTemplateKind::Custom {
            actions.extend(self.apply_message(TunnelsUiMsg::QuickOpenCustom));
        } else {
            actions.extend(self.apply_message(TunnelsUiMsg::QuickLaunchTemplate(kind)));
        }
        actions
    }

    /// Pure key-event handler for the inline Create/Edit Tunnel drawer and Quick Forward inputs.
    pub fn apply_key(
        &mut self,
        key: &str,
        key_char: Option<&str>,
        ctrl_or_cmd: bool,
        shift: bool,
    ) -> Option<Vec<HostAction>> {
        if self.ui.quick.focused_field.is_some() {
            return match key {
                "escape" => {
                    self.ui.quick.focused_field = None;
                    Some(vec![HostAction::NotifyPluginUi])
                }
                "enter" => Some(self.apply_message(TunnelsUiMsg::QuickLaunchTemplate(
                    QuickPortTemplateKind::Custom,
                ))),
                "tab" => {
                    self.ui.quick.focused_field = Some(match self.ui.quick.focused_field {
                        Some(QuickForwardField::RemoteHost) => QuickForwardField::RemotePort,
                        _ => QuickForwardField::RemoteHost,
                    });
                    Some(vec![HostAction::NotifyPluginUi])
                }
                "backspace" => {
                    self.ui.quick.backspace();
                    Some(vec![HostAction::NotifyPluginUi])
                }
                "u" if ctrl_or_cmd => {
                    self.ui.quick.clear_focused();
                    Some(vec![HostAction::NotifyPluginUi])
                }
                _ => {
                    if ctrl_or_cmd {
                        return None;
                    }
                    if let Some(ch) = key_char
                        && self.ui.quick.insert_text(ch)
                    {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                    None
                }
            };
        }
        let draft = self.ui.draft.as_mut()?;
        draft.focused_field?;
        match key {
            "escape" => {
                if let Some(mut closing) = self.ui.draft.take() {
                    closing.focused_field = None;
                    self.ui.closing_draft = Some(closing);
                }
                Some(vec![HostAction::NotifyPluginUi])
            }
            "enter" => Some(self.apply_message(TunnelsUiMsg::SaveDraft)),
            "tab" => {
                draft.cycle_focus(shift);
                Some(vec![HostAction::NotifyPluginUi])
            }
            "backspace" => {
                draft.backspace();
                Some(vec![HostAction::NotifyPluginUi])
            }
            "u" if ctrl_or_cmd => {
                draft.clear_focused();
                Some(vec![HostAction::NotifyPluginUi])
            }
            _ => {
                if ctrl_or_cmd {
                    return None;
                }
                if let Some(ch) = key_char
                    && draft.insert_text(ch)
                {
                    return Some(vec![HostAction::NotifyPluginUi]);
                }
                None
            }
        }
    }

    /// Pure paste handler for the inline Create/Edit Tunnel drawer and Quick Forward inputs.
    pub fn apply_paste(&mut self, text: &str) -> Option<Vec<HostAction>> {
        if self.ui.quick.focused_field.is_some() {
            return if self.ui.quick.insert_text(text) {
                Some(vec![HostAction::NotifyPluginUi])
            } else {
                Some(Vec::new())
            };
        }
        let draft = self.ui.draft.as_mut()?;
        draft.focused_field?;
        if draft.insert_text(text) {
            Some(vec![HostAction::NotifyPluginUi])
        } else {
            Some(Vec::new())
        }
    }
}

pub const TITLEBAR_BTN_TOGGLE: &str = "pawsh.ssh_tunnels.toggle";

fn is_tunnels_tab_active(view: &WorkspaceRenderView<'_>) -> bool {
    view.tabs
        .iter()
        .any(|tab| tab.is_active && tab.transport_id == PLUGIN_ID)
}

impl UiPlugin for SshTunnelsUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        55
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.shared.set_config_root(config_root.to_path_buf());
        self.shared
            .set_config(TunnelsPluginConfig::from_toml(config));
        self.shared.start_sampler();

        // Event-driven repaint + clipboard sync trigger: zero periodic polling when idle.
        let shared = Arc::clone(&self.shared);
        let notify = self.shared.ui_notify();
        self.ui_refresh_task = Some(if cx.is_test() {
            Task::ready(())
        } else {
            window.spawn(cx, async move |cx: &mut gpui_kit::AsyncWindowContext| {
                let mut last_rev = shared.ui_revision();
                loop {
                    let notified = notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();
                    if !shared.is_running() {
                        break;
                    }
                    let current = shared.ui_revision();
                    if current == last_rev {
                        notified.await;
                        if !shared.is_running() {
                            break;
                        }
                    }
                    let latest = shared.ui_revision();
                    let pending_clip = shared.take_pending_clipboard();
                    if latest == last_rev && pending_clip.is_none() {
                        continue;
                    }
                    last_rev = latest;
                    let res = cx.update(|window, app| {
                        if let Some(text) = pending_clip
                            && !text.is_empty()
                        {
                            app.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                        window.refresh();
                    });
                    if res.is_err() {
                        break;
                    }
                }
            })
        });

        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, _cx: &mut App) -> Vec<HostAction> {
        self.ui_refresh_task = None;
        self.ui.draft = None;
        self.ui.closing_draft = None;
        self.ui.banner = None;
        self.ui.quick = QuickForwardDraft::default();
        self.shared.set_page_open(false);
        self.shared.stop_all_and_shutdown();
        Vec::new()
    }

    fn subscribed_events(&self) -> HookFlags {
        HookFlags::ON_ACTIVE_TAB_CHANGED
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        (self
            .ui
            .draft
            .as_ref()
            .is_some_and(|d| d.focused_field.is_some())
            || self.ui.quick.focused_field.is_some())
            && !view.settings_open
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
            && is_tunnels_tab_active(view)
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        match msg.downcast::<TunnelsUiMsg>() {
            Ok(m) => self.apply_message(*m),
            Err(_) => Vec::new(),
        }
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        if matches!(event, HostEvent::ActiveTabChanged(_)) {
            let mut changed = false;
            if let Some(ref mut draft) = self.ui.draft
                && draft.focused_field.is_some()
            {
                draft.focused_field = None;
                changed = true;
            }
            if self.ui.quick.focused_field.is_some() {
                self.ui.quick.focused_field = None;
                changed = true;
            }
            if changed {
                return vec![HostAction::NotifyPluginUi];
            }
        }
        Vec::new()
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<HostAction> {
        self.shared.sync_services(view.services);
        self.dispatch_command(command_id, view.active_session.map(|s| s.id))
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
            || !is_tunnels_tab_active(view)
        {
            if let Some(ref mut draft) = self.ui.draft {
                draft.focused_field = None;
            }
            self.ui.quick.focused_field = None;
            return None;
        }
        let ctrl_or_cmd = keystroke.modifiers.control || keystroke.modifiers.platform;
        if self.ui.quick.focused_field.is_some() {
            match keystroke.key.as_str() {
                "escape" | "enter" | "tab" => {}
                "u" if ctrl_or_cmd => {}
                _ => {
                    if self.ui.quick.handle_keystroke(keystroke, cx).is_handled() {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                }
            }
        } else if let Some(ref mut draft) = self.ui.draft
            && draft.focused_field.is_some()
        {
            match keystroke.key.as_str() {
                "escape" | "enter" | "tab" => {}
                "u" if ctrl_or_cmd => {}
                _ => {
                    if draft.handle_keystroke(keystroke, cx).is_handled() {
                        return Some(vec![HostAction::NotifyPluginUi]);
                    }
                }
            }
        }
        self.apply_key(
            keystroke.key.as_str(),
            keystroke.key_char.as_deref(),
            ctrl_or_cmd,
            keystroke.modifiers.shift,
        )
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if view.settings_open
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
            || !is_tunnels_tab_active(view)
        {
            return None;
        }
        if self.ui.quick.focused_field.is_some() {
            return self.ui.quick.copy_focused_selection();
        }
        self.ui
            .draft
            .as_ref()
            .and_then(TunnelEditorDraft::copy_focused_selection)
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if view.settings_open
            || view.active_overlay.is_some()
            || view.active_popover.is_some()
            || !is_tunnels_tab_active(view)
        {
            if let Some(ref mut draft) = self.ui.draft {
                draft.focused_field = None;
            }
            self.ui.quick.focused_field = None;
            return None;
        }
        self.apply_paste(text)
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        self.handle_paste(text, view)
    }

    fn titlebar_buttons(&self) -> Vec<TitlebarButtonDescriptor> {
        vec![TitlebarButtonDescriptor {
            id: TITLEBAR_BTN_TOGGLE.to_string(),
            owner: self.id(),
            slot: TitlebarSlot::Right,
            label: SshTunnelsKey::Title.key().to_string(),
            icon_path: Some(IconName::Route.asset_path().to_string()),
        }]
    }

    fn render_titlebar_slot(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.render_titlebar_slot_filtered(slot, view, &[], sink)
    }

    fn render_titlebar_slot_filtered(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        hidden_buttons: &[String],
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        self.shared.sync_services(view.services);
        if slot == TitlebarSlot::Right {
            self.shared.set_page_open(is_tunnels_tab_active(view));
            if hidden_buttons.iter().any(|h| h == TITLEBAR_BTN_TOGGLE) {
                return Vec::new();
            }
            vec![page::render_titlebar_button(&self.shared, view, sink)]
        } else {
            Vec::new()
        }
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Right {
            return Vec::new();
        }
        page::render_status_segment(&self.shared, view, sink)
            .into_iter()
            .collect()
    }

    fn default_panel_dock(&self) -> Option<pawsh_ui::SidePanelDock> {
        // SSH Tunnels opens as a full workspace tab or standalone window, not a side drawer.
        None
    }

    fn render_workspace_view(
        &self,
        view_id: &str,
        bound_session: Option<SessionId>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if view_id != VIEW_TUNNELS {
            return None;
        }
        self.shared.sync_services(view.services);
        self.shared.set_page_open(true);
        Some(page::render_tunnels_page(
            &self.ui,
            &self.shared,
            bound_session,
            view,
            sink,
        ))
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_TUNNELS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: SshTunnelsKey::SettingsTab.key().to_string(),
            icon_path: Some(IconName::Route.asset_path().to_string()),
            priority: 65,
        }]
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        vec![
            SettingsSearchItem::new(TAB_TUNNELS, SshTunnelsKey::SettingsAutoStartTitle.key())
                .with_section(SshTunnelsKey::SettingsSectionBehavior.key())
                .with_keywords([
                    SshTunnelsKey::SettingsConflictTitle.key(),
                    SshTunnelsKey::SettingsConflictDesc.key(),
                    SshTunnelsKey::SettingsStatusBarTitle.key(),
                    SshTunnelsKey::SettingsRefreshTitle.key(),
                    "port forward",
                    "socks5",
                    "-L",
                    "-R",
                    "-D",
                ]),
        ]
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_TUNNELS {
            return None;
        }
        Some(page::render_settings_tab(&self.shared, view, sink))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::Locale;
    use pawsh_plugin_api::{PluginHost, PluginState};
    use pawsh_ssh::{
        SshProfile, SshSessionRegistry, TunnelConfig, TunnelCounters, TunnelManager, TunnelSpec,
    };
    use pawsh_ui::I18nUiExt;
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!(
            "pawsh-plugin-tunnels-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn i18n_en_and_zh_cn_have_exact_key_parity() {
        pawsh_core::assert_catalog_valid!(SshTunnelsKey);
        pawsh_core::assert_catalog_valid!(SshTunnelsCmdKey);
    }

    #[test]
    fn config_toml_roundtrip_and_clamping() {
        let pid = ProfileId::from_slug("prod-db");
        let cfg = TunnelsPluginConfig {
            tunnels: vec![
                TunnelConfig::new(
                    "Postgres",
                    pid.clone(),
                    TunnelSpec::Local {
                        bind_host: "127.0.0.1".into(),
                        local_port: 15432,
                        remote_host: "db.internal".into(),
                        remote_port: 5432,
                    },
                ),
                TunnelConfig::new(
                    "Webhook",
                    pid.clone(),
                    TunnelSpec::Remote {
                        remote_bind_host: "0.0.0.0".into(),
                        remote_port: 9000,
                        local_host: "127.0.0.1".into(),
                        local_port: 3000,
                    },
                ),
                TunnelConfig::new(
                    "Corp Proxy",
                    pid,
                    TunnelSpec::Dynamic {
                        bind_host: "127.0.0.1".into(),
                        local_port: 1080,
                    },
                ),
            ],
            auto_start_on_session_connect: false,
            proactive_conflict_probe: true,
            show_status_segment: true,
            stats_interval_ms: 100, // should clamp up to 500
        };

        let val = cfg.to_toml();
        let decoded = TunnelsPluginConfig::from_toml(Some(&val));
        assert_eq!(decoded.tunnels.len(), 3);
        assert_eq!(decoded.tunnels[0].spec, cfg.tunnels[0].spec);
        assert_eq!(decoded.tunnels[1].spec, cfg.tunnels[1].spec);
        assert_eq!(decoded.tunnels[2].spec, cfg.tunnels[2].spec);
        assert!(!decoded.auto_start_on_session_connect);
        assert_eq!(decoded.stats_interval_ms, 500);
    }

    #[test]
    fn endpoint_diagram_and_byte_rate_formatters() {
        let local = TunnelSpec::Local {
            bind_host: "127.0.0.1".into(),
            local_port: 0,
            remote_host: "db.internal".into(),
            remote_port: 5432,
        };
        assert_eq!(
            format_endpoint_diagram(&local, Some(45432)),
            "127.0.0.1:45432 → db.internal:5432"
        );

        let remote = TunnelSpec::Remote {
            remote_bind_host: String::new(),
            remote_port: 8080,
            local_host: "127.0.0.1".into(),
            local_port: 3000,
        };
        assert_eq!(
            format_endpoint_diagram(&remote, None),
            "*:8080 ← 127.0.0.1:3000"
        );

        let dynamic = TunnelSpec::Dynamic {
            bind_host: "127.0.0.1".into(),
            local_port: 1080,
        };
        assert_eq!(
            format_endpoint_diagram(&dynamic, None),
            "SOCKS5 127.0.0.1:1080"
        );

        assert_eq!(pawsh_core::format_bytes(512), "512 B");
        assert_eq!(pawsh_core::format_bytes(2048), "2.0 KB");
        assert_eq!(pawsh_core::format_bytes(5 * 1024 * 1024), "5.0 MB");
        assert_eq!(pawsh_core::format_rate(1536), "1.5 KB/s");
    }

    #[test]
    fn traffic_rate_delta_calculation_is_accurate() {
        let counters = TunnelCounters::new();
        counters.add_tx(4_096);
        counters.add_rx(16_384);
        let s1 = counters.snapshot(None);
        assert_eq!(s1.bytes_tx, 4_096);
        assert_eq!(s1.bytes_rx, 16_384);
        assert_eq!(s1.tx_bytes_per_sec, 0);

        counters.add_tx(2_048);
        counters.add_rx(8_192);
        let s2 = counters.snapshot(Some((s1.bytes_tx, s1.bytes_rx, 2.0)));
        assert_eq!(s2.tx_bytes_per_sec, 1_024);
        assert_eq!(s2.rx_bytes_per_sec, 4_096);
    }

    /// Allocates `(free_guard, reserved_free_port, blocker, blocked_port)` where
    /// `reserved_free_port` is bound *before* `blocker` so it sits behind the OS sequential
    /// ephemeral port cursor (avoiding `blocked_port + 1` collisions with parallel tests).
    fn allocate_isolated_conflict_ports() -> (TcpListener, u16, TcpListener, u16) {
        let free_guard = TcpListener::bind("127.0.0.1:0").unwrap();
        let reserved_free = free_guard.local_addr().unwrap().port();
        let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
        let blocked_port = blocker.local_addr().unwrap().port();
        assert_ne!(reserved_free, blocked_port);
        (free_guard, reserved_free, blocker, blocked_port)
    }

    #[test]
    fn proactive_port_conflict_detection_and_one_click_port_switch() {
        let (free_guard, reserved_free, occupied, busy_port) = allocate_isolated_conflict_ports();

        let shared = Arc::new(TunnelsSharedState::with_dependencies(
            Arc::new(TunnelManager::new()),
            Arc::new(SshSessionRegistry::new()),
        ));
        let pid = ProfileId::from_slug("staging");
        let tun = TunnelConfig::new(
            "Busy Local Forward",
            pid,
            TunnelSpec::Local {
                bind_host: "127.0.0.1".into(),
                local_port: busy_port,
                remote_host: "127.0.0.1".into(),
                remote_port: 5432,
            },
        );
        let tid = tun.id.clone();
        shared.upsert_tunnel(tun);
        shared.sample_once();

        let tv = shared.traffic_for(&tid);
        let conflict = tv
            .conflict
            .expect("occupied local port must produce PortConflictHint");
        assert_eq!(conflict.port, busy_port);
        let suggested = conflict.suggested_port.expect("must suggest free port");
        assert_ne!(suggested, busy_port);
        assert_eq!(shared.aggregate_stats().conflict_count, 1);

        // Apply one-click quick-fix via UI message.
        let mut ui = SshTunnelsUiPlugin::with_shared(Arc::clone(&shared));
        let mut applied_port = suggested;
        let actions = ui.apply_message(TunnelsUiMsg::ApplySuggestedPort {
            id: tid.clone(),
            port: applied_port,
        });
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );

        // If a parallel test grabbed `suggested` (e.g. Windows sequential ephemeral port
        // `busy_port + 1`) between probing and switching, fall back to our pre-reserved port.
        drop(free_guard);
        if shared.traffic_for(&tid).conflict.is_some() {
            applied_port = reserved_free;
            let retry_actions = ui.apply_message(TunnelsUiMsg::ApplySuggestedPort {
                id: tid.clone(),
                port: applied_port,
            });
            assert!(
                retry_actions
                    .iter()
                    .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
            );
        }

        let updated = shared.config();
        match &updated.tunnels[0].spec {
            TunnelSpec::Local { local_port, .. } => assert_eq!(*local_port, applied_port),
            other => panic!("expected Local spec, got {other:?}"),
        }
        assert!(
            shared.traffic_for(&tid).conflict.is_none(),
            "switching to suggested free port must clear conflict"
        );
        assert_eq!(shared.aggregate_stats().conflict_count, 0);
        drop(occupied);
    }

    #[test]
    fn imports_forwards_from_ssh_config_and_deduplicates() {
        let dir = unique_temp_dir("ssh-cfg-import");
        let ssh_cfg_path = dir.join("config");
        std::fs::write(
            &ssh_cfg_path,
            r"
Host prod-bastion
    HostName 10.10.0.5
    User ops
    LocalForward 127.0.0.1:15432 db.internal:5432
    RemoteForward 0.0.0.0:9090 127.0.0.1:3000
    DynamicForward 127.0.0.1:1080
",
        )
        .unwrap();

        let shared = Arc::new(TunnelsSharedState::with_dependencies(
            Arc::new(TunnelManager::new()),
            Arc::new(SshSessionRegistry::new()),
        ));
        shared.set_ssh_config_path_override(Some(ssh_cfg_path));

        let (count1, cfg1) = shared.import_tunnels_from_ssh_sources();
        assert_eq!(count1, 3, "must import Local, Remote, and Dynamic forwards");
        assert_eq!(cfg1.tunnels.len(), 3);
        assert!(cfg1.tunnels.iter().any(|t| matches!(
            t.spec,
            TunnelSpec::Local {
                local_port: 15432,
                ..
            }
        )));
        assert!(cfg1.tunnels.iter().any(|t| matches!(
            t.spec,
            TunnelSpec::Remote {
                remote_port: 9090,
                ..
            }
        )));
        assert!(cfg1.tunnels.iter().any(|t| matches!(
            t.spec,
            TunnelSpec::Dynamic {
                local_port: 1080,
                ..
            }
        )));

        // Re-importing is idempotent (0 duplicates added).
        let (count2, cfg2) = shared.import_tunnels_from_ssh_sources();
        assert_eq!(count2, 0);
        assert_eq!(cfg2.tunnels.len(), 3);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inline_draft_keyboard_editing_validation_and_save() {
        let shared = Arc::new(TunnelsSharedState::with_dependencies(
            Arc::new(TunnelManager::new()),
            Arc::new(SshSessionRegistry::new()),
        ));
        let host = SshProfile::new("dev-box", "10.0.0.2", "dev");
        let host_id = host.id.clone();
        shared.set_known_profiles(vec![host]);

        let mut ui = SshTunnelsUiPlugin::with_shared(Arc::clone(&shared));
        ui.apply_message(TunnelsUiMsg::StartCreate(TunnelModeChoice::Dynamic));
        // Trying to save with empty name triggers validation error.
        ui.apply_message(TunnelsUiMsg::SaveDraft);
        assert_eq!(
            ui.ui_state()
                .draft
                .as_ref()
                .and_then(|d| d.validation_error.as_deref()),
            Some("ssh_tunnels.err.name_required")
        );

        // Type name via keyboard & paste port.
        ui.apply_key("s", Some("S"), false, false);
        ui.apply_paste("OCKS Proxy");
        ui.apply_message(TunnelsUiMsg::DraftSelectProfile(host_id.clone()));
        ui.apply_message(TunnelsUiMsg::DraftFocusField(TunnelDraftField::LocalPort));
        ui.apply_key("u", None, true, false); // Ctrl+U clear
        ui.apply_paste("9150abc"); // non-digits filtered out

        let actions = ui.apply_key("enter", None, false, false).unwrap();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, HostAction::SavePluginConfig { .. }))
        );
        assert!(ui.ui_state().draft.is_none());

        let saved = shared.config();
        assert_eq!(saved.tunnels.len(), 1);
        assert_eq!(saved.tunnels[0].name, "SOCKS Proxy");
        assert_eq!(saved.tunnels[0].profile_id, host_id);
        assert_eq!(
            saved.tunnels[0].spec,
            TunnelSpec::Dynamic {
                bind_host: "127.0.0.1".into(),
                local_port: 9150
            }
        );
    }

    #[test]
    fn plugin_host_lifecycle_registers_commands_and_translations() {
        let dir = unique_temp_dir("host-lifecycle");
        let (domain, _ui) = create_plugin();
        let mut host = PluginHost::new();
        let id = host.register(domain).unwrap();
        assert_eq!(id.as_str(), PLUGIN_ID);

        let plugins_cfg = pawsh_config::PluginsConfig::default();
        host.activate_plugin(&id, &plugins_cfg, &dir).unwrap();
        assert_eq!(host.state_of(&id), Some(PluginState::Active));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_TUNNELS))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_STOP_ALL))
                .is_some()
        );
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_IMPORT_CONFIG))
                .is_some()
        );

        // Translations registered for both EN and ZH-CN.
        host.i18n().set_locale(Locale::En);
        assert_eq!(host.i18n().t("ssh_tunnels.title"), "SSH Tunnels");
        host.i18n().set_locale(Locale::ZhCn);
        assert_eq!(host.i18n().t("ssh_tunnels.title"), "SSH 隧道");

        host.deactivate_plugin(&id).unwrap();
        assert_eq!(host.state_of(&id), Some(PluginState::Inactive));
        assert!(
            host.commands()
                .get(&CommandId::from(CMD_OPEN_TUNNELS))
                .is_none()
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_saved_ssh_profiles_and_tunnels_from_config_toml_and_filters_modes() {
        let dir = unique_temp_dir("saved-profiles");
        let mut profile = SshProfile::new("analytics-db", "10.20.0.8", "analyst");
        profile.tunnels.push(TunnelConfig::new(
            "ClickHouse HTTP",
            profile.id.clone(),
            TunnelSpec::Local {
                bind_host: "127.0.0.1".into(),
                local_port: 18123,
                remote_host: "127.0.0.1".into(),
                remote_port: 8123,
            },
        ));
        let mut ssh_tbl = toml::Table::new();
        ssh_tbl.insert(
            "hosts".to_string(),
            toml::Value::try_from(vec![profile.clone()]).unwrap(),
        );
        let mut settings_tbl = toml::Table::new();
        settings_tbl.insert("pawsh.ssh".to_string(), toml::Value::Table(ssh_tbl));
        let mut plugins_tbl = toml::Table::new();
        plugins_tbl.insert("settings".to_string(), toml::Value::Table(settings_tbl));
        let mut root_tbl = toml::Table::new();
        root_tbl.insert("plugins".to_string(), toml::Value::Table(plugins_tbl));
        std::fs::write(
            dir.join("config.toml"),
            toml::to_string_pretty(&root_tbl).unwrap(),
        )
        .unwrap();

        let loaded = load_saved_ssh_profiles_from_config_root(&dir);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "analytics-db");

        let shared = Arc::new(TunnelsSharedState::with_dependencies(
            Arc::new(TunnelManager::new()),
            Arc::new(SshSessionRegistry::new()),
        ));
        shared.set_config_root(dir.clone());
        shared.set_ssh_config_path_override(Some(dir.join("nonexistent_ssh_config")));
        let (imported, cfg) = shared.import_tunnels_from_ssh_sources();
        assert_eq!(imported, 1);
        assert_eq!(cfg.tunnels[0].name, "ClickHouse HTTP");

        // Filter matching checks.
        let spec = &cfg.tunnels[0].spec;
        assert!(TunnelFilter::All.matches(spec, &pawsh_ssh::TunnelState::Stopped));
        assert!(TunnelFilter::Local.matches(spec, &pawsh_ssh::TunnelState::Stopped));
        assert!(!TunnelFilter::Remote.matches(spec, &pawsh_ssh::TunnelState::Stopped));
        assert!(!TunnelFilter::Dynamic.matches(spec, &pawsh_ssh::TunnelState::Stopped));
        assert!(!TunnelFilter::Active.matches(spec, &pawsh_ssh::TunnelState::Stopped));
        assert!(
            TunnelFilter::Active
                .matches(spec, &pawsh_ssh::TunnelState::Active { bound_port: 18123 })
        );

        // Open Tunnels command emits OpenPluginTab.
        let mut ui = SshTunnelsUiPlugin::with_shared(shared);
        let actions = ui.dispatch_command(&CommandId::from(CMD_OPEN_TUNNELS), None);
        assert!(actions.iter().any(|a| matches!(
            a,
            HostAction::OpenPluginTab { plugin_id, view_id, .. }
            if plugin_id.as_str() == PLUGIN_ID && view_id == VIEW_TUNNELS
        )));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn apply_suggested_port_and_upsert_clear_stale_tunnel_manager_conflict_error() {
        let mgr = Arc::new(TunnelManager::new());
        let reg = Arc::new(SshSessionRegistry::new());

        // Reserve a free port behind the OS ephemeral cursor, then bind a blocker socket so
        // `start_tunnel` records a real PortConflict error in `mgr`.
        let (free_guard, reserved_free, blocker, blocked_port) = allocate_isolated_conflict_ports();
        let profile = SshProfile::new("prod-db", "10.0.0.5", "ops");
        let live =
            pawsh_ssh::LiveSshSession::new_detached(SessionId::new(), Arc::new(profile.clone()));
        let tunnel = TunnelConfig::new(
            "PG",
            profile.id.clone(),
            TunnelSpec::Local {
                bind_host: "127.0.0.1".into(),
                local_port: blocked_port,
                remote_host: "127.0.0.1".into(),
                remote_port: 5432,
            },
        );
        let tid = tunnel.id.clone();

        let err = mgr.start_tunnel(tunnel.clone(), live).await.unwrap_err();
        let suggested = match err {
            pawsh_ssh::TunnelError::PortConflict(hint) => {
                hint.suggested_port.expect("suggested free port")
            }
            other => panic!("expected PortConflict, got {other:?}"),
        };
        assert_ne!(suggested, blocked_port);
        assert!(matches!(
            mgr.state(&tid),
            pawsh_ssh::TunnelState::Error { .. }
        ));

        let shared = Arc::new(TunnelsSharedState::with_dependencies(Arc::clone(&mgr), reg));
        shared.update_config(|cfg| cfg.tunnels.push(tunnel));
        shared.sample_once();
        assert!(matches!(
            shared.traffic_for(&tid).state,
            pawsh_ssh::TunnelState::Error { .. }
        ));

        // One-click Switch to suggested port must immediately clear the cached conflict error.
        assert!(shared.apply_suggested_port(&tid, suggested).is_some());
        assert_eq!(mgr.state(&tid), pawsh_ssh::TunnelState::Stopped);
        assert_eq!(
            shared.traffic_for(&tid).state,
            pawsh_ssh::TunnelState::Stopped
        );

        // If a parallel test grabbed `suggested` (e.g. `blocked_port + 1`) between probing and
        // switching, release our pre-reserved port and switch to it deterministically.
        drop(free_guard);
        if shared.traffic_for(&tid).conflict.is_some() {
            assert!(shared.apply_suggested_port(&tid, reserved_free).is_some());
            assert_eq!(mgr.state(&tid), pawsh_ssh::TunnelState::Stopped);
            assert_eq!(
                shared.traffic_for(&tid).state,
                pawsh_ssh::TunnelState::Stopped
            );
        }
        assert!(shared.traffic_for(&tid).conflict.is_none());

        drop(blocker);
    }

    #[test]
    fn tunnel_draft_supports_selection_copy_and_caret_replace() {
        let mut draft = TunnelEditorDraft::new_for_mode(TunnelModeChoice::Local, None);
        draft.name.set_text("prod-postgres");
        draft.set_field_selection(TunnelDraftField::Name, Some(5), 13);
        assert_eq!(draft.copy_focused_selection().as_deref(), Some("postgres"));
        assert!(draft.insert_text("redis"));
        assert_eq!(draft.name.text(), "prod-redis");

        draft.set_field_selection(TunnelDraftField::LocalPort, Some(0), 4);
        assert!(draft.insert_text("6379abc"));
        assert_eq!(draft.local_port.text(), "6379");

        draft.name.clear();
        let err = draft.build_config().unwrap_err();
        draft.validation_error = Some(err.to_string());
        assert_eq!(draft.invalid_field(), Some(TunnelDraftField::Name));
    }

    #[test]
    fn tunnels_consumes_shared_ssh_profiles_service_and_filters_events() {
        let shared = Arc::new(TunnelsSharedState::new());
        let ui = SshTunnelsUiPlugin::new();

        // Settings tab descriptor uses i18n key resolved via I18nUiExt.
        let tabs = ui.settings_tabs();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0].label, SshTunnelsKey::SettingsTab.key());
        let reg = pawsh_core::I18nRegistry::new();
        reg.register_bundles(&PluginId::from(PLUGIN_ID), SSH_TUNNELS_BUNDLES);
        assert_eq!(
            reg.snapshot().resolve_settings_tab_label(&tabs[0]).as_ref(),
            "SSH Tunnels"
        );

        // Subscribed events only include ActiveTabChanged.
        assert_eq!(ui.subscribed_events(), HookFlags::ON_ACTIVE_TAB_CHANGED);

        // ServiceRegistry shared SSH profiles snapshot populates known_profiles with 0 disk I/O.
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let published = Arc::new(parking_lot::RwLock::new(vec![SshProfile::new(
            "shared-bastion",
            "10.88.0.1",
            "ops",
        )]));
        services.register(PluginId::from("pawsh.ssh"), Arc::clone(&published));
        shared.sync_services(&services);
        shared.refresh_known_profiles();
        let known = shared.known_profiles();
        assert_eq!(known.len(), 1);
        assert_eq!(known[0].name, "shared-bastion");
    }

    #[test]
    fn titlebar_button_filters_while_preserving_side_effects() {
        let shared = Arc::new(TunnelsSharedState::new());
        let ui = SshTunnelsUiPlugin::with_shared(Arc::clone(&shared));

        let btns = ui.titlebar_buttons();
        assert_eq!(btns.len(), 1);
        assert_eq!(btns[0].id, TITLEBAR_BTN_TOGGLE);
        assert_eq!(btns[0].slot, TitlebarSlot::Right);
        assert_eq!(
            btns[0].icon_path.as_deref(),
            Some(IconName::Route.asset_path())
        );

        let theme = Arc::new(pawsh_ui::ResolvedTheme::core_default());
        let motion = pawsh_ui::MotionPolicy::instant();
        let i18n = pawsh_core::I18nRegistry::new().snapshot();
        let term_cfg = pawsh_ui::TerminalSettings::default();
        let commands = pawsh_plugin_api::CommandRegistry::new();
        let services = pawsh_plugin_api::ServiceRegistry::new();
        let published = Arc::new(parking_lot::RwLock::new(vec![SshProfile::new(
            "synced-host",
            "10.0.0.2",
            "admin",
        )]));
        services.register(PluginId::from("pawsh.ssh"), published);
        let tab_id = pawsh_core::TabId::new();
        let tabs = [pawsh_ui::TabSummary {
            id: tab_id,
            title: "Tunnels".to_string(),
            transport_id: PLUGIN_ID.to_string(),
            icon_path: None,
            color_tag: None,
            connection_state: ConnectionState::Connected,
            pane_count: 1,
            is_active: true,
            focused_session_id: None,
            has_custom_title: false,
            is_plugin_view: true,
            running_command: None,
        }];
        let view = WorkspaceRenderView {
            window_id: pawsh_core::WindowId::new(),
            theme: &theme,
            motion: &motion,
            i18n: &i18n,
            system_tone: pawsh_core::ThemeTone::Dark,
            system_accent: None,
            terminal_settings: &term_cfg,
            active_sessions_display: pawsh_ui::ActiveSessionsDisplay::default(),
            chrome_layout: pawsh_ui::ChromeLayoutState::default(),
            tabs: &tabs,
            active_tab: tab_id,
            active_pane: None,
            active_session: None,
            active_cursor: None,
            active_env_style: None,
            all_sessions: &[],
            zoomed_pane: None,
            font_zoom_percent: None,
            window_focused: true,
            viewport_size: gpui_kit::size(gpui_kit::px(1100.0), gpui_kit::px(760.0)),
            active_overlay: None,
            active_popover: None,
            settings_open: false,
            active_settings_tab: None,
            active_settings_sub_section: None,
            settings_highlight_anchor: None,
            mcp_server_enabled: false,
            reduce_motion: false,
            commands: &commands,
            quick_connect: &[],
            plugin_descriptors: &[],
            services: &services,
        };
        let sink: HostActionSink = std::rc::Rc::new(|_, _, _| {});

        assert_eq!(
            ui.render_titlebar_slot_filtered(TitlebarSlot::Right, &view, &[], &sink)
                .len(),
            1
        );
        shared.set_page_open(false);
        let hidden_out = ui.render_titlebar_slot_filtered(
            TitlebarSlot::Right,
            &view,
            &[TITLEBAR_BTN_TOGGLE.to_string()],
            &sink,
        );
        assert_eq!(hidden_out.len(), 0);
        assert!(shared.is_page_open());
        shared.refresh_known_profiles();
        assert_eq!(shared.known_profiles().len(), 1);
    }
}
