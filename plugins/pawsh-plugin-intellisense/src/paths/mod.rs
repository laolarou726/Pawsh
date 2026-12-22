//! Local filesystem path completion and zero-subprocess live-context dynamic providers.
//!
//! - [`local`]: Upgraded local [`PathProvider`] with symlink-to-directory resolution, pre-cap
//!   sorting up to 4096 entries, true LRU caching, coalesced latest-wins background scanning,
//!   micro-budgeted fast-sync fallback for instant first-frame `cd ` completions, and full
//!   Windows/POSIX/MSYS path & quote-aware shell escaping support.
//! - [`dynamic`]: TTL-cached [`DynamicProviderRegistry`] for zero-subprocess live context
//!   (Git branches/tags/remotes/stashes/worktrees/status, SSH hosts, Cargo/npm/Make/just/Compose
//!   targets, Kubernetes contexts/namespaces, systemd units, POSIX signals, env vars, and
//!   read-only Fish completion flag discovery).

pub mod dynamic;
pub mod local;

pub use dynamic::{
    DynamicCandidate, DynamicFlagHint, DynamicProviderRegistry, DynamicQueryResult,
    complete_env_vars, lookup_external_flags, parse_fish_completions,
};
pub use local::{
    DIR_CACHE_STALE_TTL, DIR_CACHE_TTL, DirEntryInfo, DirLookup, FAST_SYNC_ENTRY_BUDGET,
    FAST_SYNC_TIME_BUDGET, MAX_CACHED_DIRS_PER_LISTING, MAX_CACHED_FILES_PER_LISTING,
    MAX_LRU_DIRS, MAX_SCAN_ENTRIES, PathCompleteOptions, PathCompletionV2, PathProvider,
};
