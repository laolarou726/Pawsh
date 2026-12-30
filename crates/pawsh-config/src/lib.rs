//! Core Pawsh configuration model, UI & logging settings, plugin settings persistence,
//! legacy v0 migration, and atomic TOML `ConfigStore`.
//!
//! Layer 1 of the workspace DAG: depends ONLY on `pawsh-core`. Contains zero SSH types,
//! zero built-in theme catalogs, and zero UI framework dependencies.

pub mod app_config;
pub mod appearance;
pub mod bundle;
pub mod history;
pub mod keybindings;
pub mod launch_configs;
pub mod logging;
pub mod migrations;
pub mod plugins;
pub mod recent_workspaces;
pub mod recovery;
pub mod schema;
pub mod store;
pub mod terminal;
pub mod ui;
pub mod unknown_keys;
pub mod update;
pub mod window;
pub mod workspace;
pub mod workspace_trust;

pub use app_config::{AppConfig, migrate_legacy_v0_table};
pub use appearance::{
    AppearanceOverrides, BackgroundImageFit, GlobalAppearanceBaseline, ProfileAppearancesConfig,
    ResolvedAppearance, apply_resolved_to_terminal_settings, global_baseline_from_terminal,
};
pub use bundle::{
    BUNDLE_MANIFEST_FILENAME, BundleEntryKind, BundleError, BundleFileDiff, BundleManifestEntry,
    BundleWarning, ConfigSectionDiff, DiffChangeKind, ExportBundleSummary, FileChangeKind,
    ImportApplyResult, ImportBundlePreview, MAX_BUNDLE_ENTRIES, MAX_BUNDLE_SINGLE_ENTRY_BYTES,
    MAX_BUNDLE_TOTAL_UNCOMPRESSED_BYTES, MAX_BUNDLE_ZIP_BYTES, PRE_IMPORT_BACKUP_PREFIX,
    PRE_RESET_BACKUP_PREFIX, ResetSettingsResult, SETTINGS_BACKUPS_DIRNAME,
    SETTINGS_BUNDLE_FORMAT_VERSION, SettingsBundleManifest, apply_settings_bundle_import,
    export_settings_bundle, inspect_settings_bundle, reset_all_settings_with_backup,
    suggested_export_filename,
};
pub use history::{CtrlRMode, HistorySettings};
pub use keybindings::{
    KeybindingConflict, KeybindingEntry, KeybindingOverride, KeybindingPlatform, KeybindingsConfig,
    NormalizedChord, detect_keybinding_conflicts, normalize_chord,
};
pub use launch_configs::{
    LAUNCH_CONFIGS_FILENAME, LAUNCH_CONFIGS_SCHEMA_VERSION, LaunchConfig, LaunchConfigError,
    LaunchConfigStore, LaunchConfigsFile, LaunchPaneSpec, LaunchSplitNode, LaunchTabSpec,
    MAX_ENV_VARS_PER_PANE, MAX_LAUNCH_CONFIG_DESC_CHARS, MAX_LAUNCH_CONFIG_NAME_CHARS,
    MAX_LAUNCH_CONFIGS, MAX_PANES_PER_TAB, MAX_REPO_WORKSPACE_FILE_BYTES, MAX_SPLIT_TREE_DEPTH,
    MAX_STARTUP_COMMANDS_PER_PANE, MAX_TABS_PER_LAUNCH_CONFIG, MAX_TRUSTED_WORKSPACES,
    REPO_WORKSPACE_DIR, REPO_WORKSPACE_FILENAME, RepoWorkspaceConfig, WORKSPACE_TRUST_FILENAME,
    WORKSPACE_TRUST_SCHEMA_VERSION, WorkspaceTrustEntry, WorkspaceTrustFile, WorkspaceTrustStatus,
    WorkspaceTrustStore, load_repo_workspace_config, resolve_launch_pane_cwd, sha256_hex,
};
pub use logging::LogConfig;
pub use migrations::{
    CONFIG_VERSION_FIELD, CURRENT_CONFIG_VERSION, MAX_PRE_MIGRATION_BACKUPS, MigrationOutcome,
    MigrationStep, MigrationStepResult, PRE_MIGRATION_BACKUP_PREFIX, backup_pre_migration_bytes,
    default_config_version, list_pre_migration_backups, migrate_config_table,
    prune_pre_migration_backups, registered_migrations,
};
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
pub use schema::{
    CONFIG_SCHEMA_DIRECTIVE, CONFIG_SCHEMA_DIRECTIVE_PREFIX, CONFIG_SCHEMA_URL,
    ensure_schema_directive, extract_schema_directive, generate_config_schema,
    generate_config_schema_json, generate_config_schema_value,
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
pub use ui::{
    ActiveSessionsDisplay, SettingsLayoutMode, SidePanelDock, UiDensity, UiSettings,
    WindowCloseBehavior,
};
pub use unknown_keys::{
    ConfigLoadReport, MAX_REPORTED_UNKNOWN_KEYS, UnknownKeysReport, detect_unknown_keys,
    detect_unknown_keys_in_toml_str,
};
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
