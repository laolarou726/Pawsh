//! Universal zero-UI Plugin API for Pawsh (Layer 1 — `Send + Sync`, headless-testable).
//!
//! Provides:
//! - Plugin metadata, capability bitmask, and lifecycle state machine ([`manifest`])
//! - Lock-free `AtomicU64` hot-path hook gating ([`hooks`])
//! - Unified command & cross-platform keybinding registry ([`commands`])
//! - Transport & Quick-Connect extension traits ([`transport`])
//! - Typed [`HostEvent`] & deferred [`HostAction`] command bus ([`events`])
//! - [`PawshPlugin`] lifecycle trait and fault-isolated [`PluginHost`] ([`lifecycle`], [`host`])

pub mod commands;
pub mod events;
pub mod hooks;
pub mod host;
pub mod lifecycle;
pub mod manifest;
pub mod transport;

pub use commands::{CommandId, CommandRegistry, CommandSpec, KeybindingSpec};
pub use events::{
    CliFlagSpec, HostAction, HostEvent, OverlayId, SettingsTabDescriptor, StatusAlign,
    TitlebarSlot,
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
pub use transport::{QuickConnectEntry, QuickConnectProvider, TransportProvider};
