//! Core Pawsh configuration model, UI & logging settings, plugin settings persistence,
//! legacy v0 migration, and atomic TOML `ConfigStore`.
//!
//! Layer 1 of the workspace DAG: depends ONLY on `pawsh-core`. Contains zero SSH types,
//! zero built-in theme catalogs, and zero UI framework dependencies.

pub mod app_config;
pub mod logging;
pub mod plugins;
pub mod store;
pub mod terminal;
pub mod ui;
pub mod update;

pub use app_config::{AppConfig, migrate_legacy_v0_table};
pub use logging::LogConfig;
pub use plugins::PluginsConfig;
pub use store::{ConfigError, ConfigStore};
pub use terminal::{
    CursorStyle, RightClickAction, TerminalSettings, default_font_fallbacks, default_font_family,
};
pub use ui::{UiSettings, WindowCloseBehavior};
pub use update::{UpdateChannel, UpdateSettings};
