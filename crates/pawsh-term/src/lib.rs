//! High-performance VT/ANSI terminal emulation engine, bounded local PTY transport,
//! and GPUI-free background session worker.

pub mod engine;
pub mod profiles;
pub mod pty;
pub mod worker;

pub use engine::{
    DEFAULT_SCROLLBACK_LINES, EXTRACT_SLICE_ROWS, MAX_COMMAND_BLOCKS, MAX_MINIMAP_BUCKETS,
    MAX_SEARCH_MATCHES, PromptSnapshot, SEARCH_PAGE_LINES, SearchIndex, TerminalEngine, TextPage,
    nearest_match_index,
};
pub use profiles::{
    LocalProfileCatalog, LocalProfileKind, LocalProfileSource, LocalTerminalProfile,
    VisualStudioInstance, WindowsDiscoveryContext, detect_windows_fallback_profiles,
    discover_local_profiles, discover_local_profiles_fast, expand_windows_env_vars,
    find_windows_terminal_settings_path, parse_windows_terminal_settings,
    split_windows_commandline, strip_jsonc,
};
pub use pty::LocalPtyTransport;
pub use worker::{SessionWorkerHandle, WorkerConfig};
