//! Configuration store, theme palette definitions, built-in theme registry,
//! acrylic/vibrancy settings, terminal preferences, and saved SSH host catalog.

pub mod model;
pub mod registry;
pub mod store;

pub use model::{
    AcrylicSettings, AnsiPalette, AppConfig, BackdropMode, SshHostConfig, TerminalSettings, Theme,
    ThemeColors,
};
pub use registry::ThemeRegistry;
pub use store::{ConfigError, ConfigStore};
