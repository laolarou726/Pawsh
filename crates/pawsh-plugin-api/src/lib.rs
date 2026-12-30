//! Universal zero-UI Plugin API for Pawsh (Layer 1 — `Send + Sync`, headless-testable).
//!
//! Provides:
//! - Plugin metadata, capability bitmask, and lifecycle state machine ([`manifest`])
//! - Lock-free `AtomicU64` hot-path hook gating ([`hooks`])
//! - Unified command & cross-platform keybinding registry ([`commands`])
//! - Transport & Quick-Connect extension traits ([`transport`])
//! - Decoupled cross-plugin runtime service registry & Core services ([`services`])
//! - Typed [`HostEvent`] & deferred [`HostAction`] command bus ([`events`])
//! - [`PawshPlugin`] lifecycle trait and fault-isolated [`PluginHost`] ([`lifecycle`], [`host`])

pub mod commands;
pub mod events;
pub mod hooks;
pub mod host;
pub mod lifecycle;
pub mod manifest;
pub mod services;
pub mod ssh_tunnel;
pub mod transport;

pub use commands::{
    CommandId, CommandRegistry, CommandShortcutMetadata, CommandSpec, EffectiveKeybinding,
    KeybindingSpec,
};
pub use events::{
    CliFlagSpec, CommandExecutionContext, CommandInterceptDecision, GuardSeverity, HostAction,
    HostEvent, MAX_TERMINAL_LINE_EVENT_BYTES, NotificationUrgency, OverlayId, PluginActions,
    SessionCwdUpdate, SettingsBadgeTone, SettingsSearchItem, SettingsSubSectionDescriptor,
    SettingsTabDescriptor, StatusAlign, TerminalBarDock, TerminalInputKind, TerminalLineEvent,
    TerminalNotificationPayload, TerminalNotificationSource, TerminalProgressState,
    TerminalProgressUpdate, TerminalRawChunkEvent, TitlebarButtonDescriptor, TitlebarSlot,
};
pub use hooks::{ActiveHookMask, HookFlags};
pub use host::PluginHost;
pub use lifecycle::{
    PawshPlugin, PluginActivateContext, PluginDeactivateContext, PluginError, PluginInitContext,
    PluginResult,
};
pub use manifest::{
    PluginCapabilities, PluginCategory, PluginDescriptor, PluginManifest, PluginState,
};
pub use pawsh_config::{
    ActiveSessionsDisplay, KeybindingConflict, KeybindingEntry, KeybindingOverride,
    KeybindingPlatform, KeybindingsConfig, NormalizedChord, PluginsConfig, SidePanelDock,
    detect_keybinding_conflicts, normalize_chord,
};
pub use services::{
    AdoptedTabGroupInfo, AdoptedTabOrgMetadata, AsyncRuntimeService, BroadcastTargetInfo,
    CORE_CMD_DELETE_LAUNCH_CONFIG_PREFIX, CORE_CMD_LAUNCH_CONFIG_PREFIX,
    CORE_CMD_LAUNCH_REPO_CONFIG_PREFIX, CORE_CMD_MANAGE_LAUNCH_CONFIGS,
    CORE_CMD_REVOKE_WORKSPACE_TRUST_PREFIX, CORE_CMD_SAVE_LAUNCH_CONFIG, CORE_SERVICE_OWNER,
    CommandExecutionInterceptor, EnvironmentStylePolicy, EphemeralTunnelCloser,
    EphemeralTunnelHandle, EphemeralTunnelRequest, InlineRowHighlighterService,
    KeybindingsSnapshotProvider, LaunchConfigService, LaunchConfigSource, LaunchConfigSummary,
    LocalVaultKeyProvider, ObserverInterest, PaneSlotRect, PanelDockRegistry,
    ProfileAppearanceLookup, ProfileAppearanceProvider, RemoteCommandRunner, RunbooksSyncProvider,
    SearchOverlayStore, ServiceRegistry, SessionExporter, SettingsSnapshotProvider,
    ShaderEffectPreset, ShaderVisualSpec, SnippetExecutionMode, SnippetLaunchContext,
    SnippetProvider, SnippetSummary, SshJumpHostSummary, SshJumpTunnelError, SshJumpTunnelProvider,
    SyncContributor, SyncContributorRegistry, SyncScopeDescriptor, TabDragPayload,
    TabDragVisualMode, TabDropIndicator, TabGroupSnapshot, TabOrgSnapshot, TabOrganizationProvider,
    TabSlotRect, TerminalOutputObserver, TerminalOutputObserverRegistry, TerminalSessionInspector,
    ThemeCatalogEntry, ThemeCatalogProvider, TranscriptExportContext, TranscriptExportFormat,
    VisualEffectsDescriptor, VisualEffectsProvider, WallpaperFitKind, WallpaperVisualSpec,
    WorkspaceHub, WorkspaceWindowInfo, decode_launch_config_command_id,
    encode_launch_config_command_id,
};
pub use transport::{
    ConnectionCreateAction, ConnectionProviderMeta, DesktopSessionProvider, QuickConnectEntry,
    QuickConnectProvider, TransportProvider,
};
