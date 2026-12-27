//! Core Pawsh configuration model, UI & logging settings, plugin settings persistence,
//! legacy v0 migration, and atomic TOML `ConfigStore`.
//!
//! Layer 1 of the workspace DAG: depends ONLY on `pawsh-core`. Contains zero SSH types,
//! zero built-in theme catalogs, and zero UI framework dependencies.

pub mod app_config;
pub mod appearance;
pub mod history;
pub mod keybindings;
pub mod logging;
pub mod plugins;
pub mod recent_workspaces;
pub mod recovery;
pub mod store;
pub mod terminal;
pub mod ui;
pub mod update;
pub mod window;
pub mod workspace;

pub use app_config::{AppConfig, migrate_legacy_v0_table};
pub use appearance::{
    AppearanceOverrides, BackgroundImageFit, GlobalAppearanceBaseline, ProfileAppearancesConfig,
    ResolvedAppearance, apply_resolved_to_terminal_settings, global_baseline_from_terminal,
};
pub use history::{CtrlRMode, HistorySettings};
pub use keybindings::{
    KeybindingConflict, KeybindingEntry, KeybindingOverride, KeybindingPlatform, KeybindingsConfig,
    NormalizedChord, detect_keybinding_conflicts, normalize_chord,
};
pub use logging::LogConfig;
pub use pawsh_core::AmbiguousWidth;
pub use plugins::PluginsConfig;
pub use recent_workspaces::{
    MAX_PINNED_WORKSPACE_FOLDERS, MAX_RECENT_WORKSPACE_FOLDERS, RECENT_WORKSPACES_VERSION,
    RecentWorkspacesState, RecentWorkspacesStore, WorkspaceFolderEntry,
    normalize_workspace_folder_path, workspace_folder_comparison_key,
};
pub use recovery::{
    CONFIG_BACKUP_PREFIX, ConfigRecoveryState, MAX_BROKEN_CONFIG_BACKUPS, byte_offset_to_line_col,
    extract_toml_error_details, extract_utf8_error_details, list_broken_config_backups,
    prune_broken_config_backups,
};
pub use store::{
    ConfigError, ConfigStore, ConfigWatchEvent, ConfigWatchOptions, ConfigWatchState,
    ConfigWatcherHandle, sha256_bytes,
};
pub use terminal::{
    AudioBellMode, ClickToMoveCursorMode, ClipboardReadPolicy, CursorStyle, MiddleClickAction,
    NewSessionWorkingDirMode, OptionAsAlt, PasteSafetySettings, RightClickAction,
    ShellIntegrationMode, TerminalSettings, default_font_fallbacks, default_font_family,
    default_minimum_contrast, default_term, default_word_separators,
};
pub use ui::{ActiveSessionsDisplay, UiDensity, UiSettings, WindowCloseBehavior};
pub use update::{UpdateChannel, UpdateSettings};
pub use window::{
    QuakeEdge, QuakeLayoutPreset, QuakeLayoutSettings, QuakeMonitor, QuakeSettings,
    QuakeStatusBarMode, QuakeTabBarMode, WindowSettings, WindowStartupSizeMode,
};
pub use workspace::{
    ClosedTabEntry, PersistedLayoutNode, PersistedSessionRef, PersistedTab, PersistedTabGroup,
    PersistedWindowState, WORKSPACE_STATE_VERSION, WindowBoundsState, WorkspaceSettings,
    WorkspaceState, WorkspaceStore,
};
