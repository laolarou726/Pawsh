//! Unified v2 terminal IntelliSense engine: dialect-aware parsing, non-inverted contextual
//! ranking, platform/distro/`$PATH` capability filtering, live filesystem & dynamic providers,
//! and strict local/remote isolation.

mod completion;
mod paths_history;
mod ranking;
mod spec_lookup;

#[cfg(test)]
mod tests;

pub use self::paths_history::{compute_replacement_bytes, should_chain_after_accept};
pub use self::ranking::{FuzzyMatcher, score_history_entry, score_order};
pub use crate::config::IntelliSenseConfig;
pub use crate::types::{
    ActiveParamHint, CommandSignature, CompletionItem, CompletionKind, CompletionResult,
};

use crate::env::SessionEnvRegistry;
use crate::fig_specs::FigSpecRegistry;
use crate::history::HistoryStore;
use crate::paths::DynamicProviderRegistry;
use crate::paths::PathProvider;
use crate::remote::RemoteIntelliSenseProvider;
use crate::types::SessionEnvSnapshot;
use parking_lot::Mutex;
use parking_lot::RwLock;
use pawsh_core::SessionId;
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Unified v2 Completion Engine
// ---------------------------------------------------------------------------

/// Input parameters for a single v2 completion evaluation.
#[derive(Clone, Debug)]
pub struct CompletionRequest<'a> {
    pub line_before_cursor: &'a str,
    pub session_id: Option<SessionId>,
    pub cwd: Option<&'a str>,
    pub transport_id: Option<&'a str>,
    pub env: &'a SessionEnvSnapshot,
    pub config: &'a IntelliSenseConfig,
    pub manual_trigger: bool,
    pub allow_sync_fs: bool,
    pub allow_fast_sync_fallback: bool,
    pub allow_remote_bg_fetch: bool,
    pub bg_ready_notify: Option<&'a Arc<tokio::sync::Notify>>,
}

/// Coordinates platform-filtered CLI specs, `$PATH`/builtins, live local & remote filesystems,
/// dynamic context providers (Git/SSH/Cargo/npm/Make/just/Compose/Kube/systemd/signals/env),
/// and strictly scoped secondary shell history into ranked [`CompletionResult`]s.
pub struct IntelliSenseEngine {
    history: Arc<RwLock<HistoryStore>>,
    paths: Mutex<PathProvider>,
    dynamic: Mutex<DynamicProviderRegistry>,
    env: Arc<SessionEnvRegistry>,
    remote: Arc<RemoteIntelliSenseProvider>,
    fig_specs: Arc<FigSpecRegistry>,
    matcher: FuzzyMatcher,
}

impl Default for IntelliSenseEngine {
    fn default() -> Self {
        Self::new(Arc::new(RwLock::new(HistoryStore::default())))
    }
}

impl IntelliSenseEngine {
    pub fn new(history: Arc<RwLock<HistoryStore>>) -> Self {
        Self::with_components(
            history,
            Arc::new(SessionEnvRegistry::new()),
            Arc::new(RemoteIntelliSenseProvider::new()),
        )
    }

    /// Creates an engine with an explicit [`RemoteIntelliSenseProvider`] (ideal for tests).
    pub fn with_remote(
        history: Arc<RwLock<HistoryStore>>,
        remote: Arc<RemoteIntelliSenseProvider>,
    ) -> Self {
        Self::with_components(history, Arc::new(SessionEnvRegistry::new()), remote)
    }

    /// Creates an engine with explicit history, environment registry, and remote provider.
    pub fn with_components(
        history: Arc<RwLock<HistoryStore>>,
        env: Arc<SessionEnvRegistry>,
        remote: Arc<RemoteIntelliSenseProvider>,
    ) -> Self {
        Self {
            history,
            paths: Mutex::new(PathProvider::new()),
            dynamic: Mutex::new(DynamicProviderRegistry::new()),
            env,
            remote,
            fig_specs: Arc::new(FigSpecRegistry::default()),
            matcher: FuzzyMatcher,
        }
    }

    #[inline]
    pub fn history(&self) -> &Arc<RwLock<HistoryStore>> {
        &self.history
    }

    #[inline]
    pub fn env_registry(&self) -> &Arc<SessionEnvRegistry> {
        &self.env
    }

    #[inline]
    pub fn remote(&self) -> &Arc<RemoteIntelliSenseProvider> {
        &self.remote
    }

    #[inline]
    pub fn fig_specs(&self) -> &Arc<FigSpecRegistry> {
        &self.fig_specs
    }

    #[inline]
    pub fn matcher(&self) -> &FuzzyMatcher {
        &self.matcher
    }

    pub fn clear_path_cache(&self) {
        self.paths.lock().clear_cache();
        self.dynamic.lock().clear_cache();
        self.remote.clear_path_cache();
    }

    pub fn mark_paths_stale(&self) {
        self.paths.lock().mark_all_stale();
        self.dynamic.lock().mark_all_stale();
    }

    pub fn prefetch_local_dir(&self, dir: &str, notify: Option<&Arc<tokio::sync::Notify>>) {
        self.paths.lock().prefetch_dir(dir, notify);
    }

    pub fn path_cache_revision(&self) -> u64 {
        self.paths.lock().revision()
    }

    pub fn dynamic_cache_revision(&self) -> u64 {
        self.dynamic.lock().revision()
    }

    pub fn env_revision(&self) -> u64 {
        self.env.revision()
    }

    pub fn fig_specs_revision(&self) -> u64 {
        self.fig_specs.revision()
    }

    pub fn remote_path_cache_revision(&self) -> u64 {
        self.remote.path_cache_revision()
    }

    pub fn remote_history_revision(&self) -> u64 {
        self.remote.history_revision()
    }

    pub fn remote_git_cache_revision(&self) -> u64 {
        self.remote.git_cache_revision()
    }
}
