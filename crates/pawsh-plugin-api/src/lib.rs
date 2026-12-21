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
pub mod transport;

pub use commands::{CommandId, CommandRegistry, CommandSpec, KeybindingSpec};
pub use events::{
    CliFlagSpec, HostAction, HostEvent, OverlayId, SettingsTabDescriptor, StatusAlign,
    TerminalBarDock, TerminalInputKind, TitlebarSlot,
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
pub use pawsh_config::PluginsConfig;
pub use services::{
    AsyncRuntimeService, BroadcastTargetInfo, CORE_SERVICE_OWNER, RemoteCommandRunner,
    SearchOverlayStore, ServiceRegistry, SettingsSnapshotProvider, TabGroupSnapshot,
    TabOrgSnapshot, TabOrganizationProvider, TerminalSessionInspector, WorkspaceHub,
};
pub use transport::{QuickConnectEntry, QuickConnectProvider, TransportProvider};
