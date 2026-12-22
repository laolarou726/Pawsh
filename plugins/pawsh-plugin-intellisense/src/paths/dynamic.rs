//! Zero-subprocess, TTL-cached dynamic live-context completion providers and side-effect-free
//! Fish completion flag discovery.
//!
//! Serves cached dynamic completions synchronously in microseconds (`Arc<[DynamicCandidate]>`)
//! with a fast micro-budgeted sync path for small local config/repo files and a coalesced
//! per-provider background refresh worker that bumps an `AtomicU64` revision and signals
//! `bg_ready_notify`.
//!
//! Supported providers (`crate::types::DynamicProviderKind`):
//! - **Git** (5s TTL, zero subprocesses except bounded 300ms async `GitModifiedFiles`):
//!   `GitBranches`, `GitTags`, `GitRemotes`, `GitRefs`, `GitStashes`, `GitModifiedFiles`
//!   (supports regular `.git/` directories AND worktree/submodule `.git` gitdir files).
//! - **SSH** (30s TTL): `SshHosts` (`~/.ssh/config` with `Include` + cycle protection + wildcard
//!   skipping + non-hashed `~/.ssh/known_hosts`).
//! - **Project targets** (8s TTL): `CargoPackages`, `CargoBins`, `CargoExamples`, `CargoFeatures`,
//!   `NpmScripts`, `MakeTargets`, `JustRecipes`, `DockerComposeServices`.
//! - **Cloud & system**: `KubeContexts`, `KubeNamespaces` (15s TTL), `SystemdUnits` (30s TTL,
//!   Linux), `Signals` (static POSIX table), `EnvVars` & `ShellCommands` (from
//!   [`SessionEnvSnapshot`]).
//! - **Side-effect-free external flag hints**: cached read-only Fish completion parser
//!   (`lookup_external_flags` / `parse_fish_completions`) that NEVER executes unknown commands.

use crate::parser::EnvVarStyle;
use crate::paths::local::resolve_cwd_path;
use crate::types::{
    CompletionItem, CompletionKind, DynamicProviderKind, SessionEnvSnapshot, ShellDialect,
};
use parking_lot::{Condvar, Mutex, RwLock};
use pawsh_core::glob_match_ci;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const GIT_TTL: Duration = Duration::from_secs(5);
const GIT_STATUS_TTL: Duration = Duration::from_secs(2);
const GIT_STATUS_TIMEOUT: Duration = Duration::from_millis(300);
const SSH_TTL: Duration = Duration::from_secs(30);
const PROJECT_TTL: Duration = Duration::from_secs(8);
const KUBE_TTL: Duration = Duration::from_secs(15);
const SYSTEMD_TTL: Duration = Duration::from_secs(30);

const MAX_CACHE_ENTRIES: usize = 128;
const MAX_FISH_CACHE_ENTRIES: usize = 128;
const MAX_ANCESTOR_DEPTH: usize = 64;
const MAX_FAST_SYNC_FILE_BYTES: u64 = 256 * 1024;
const MAX_READ_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_GIT_REFS_SCAN: usize = 512;
const MAX_SSH_INCLUDE_DEPTH: usize = 8;
const MAX_SYSTEMD_UNITS: usize = 1024;
const MAX_GIT_STATUS_BYTES: usize = 128 * 1024;

/// A single live-context completion candidate produced by a dynamic provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicCandidate {
    /// Primary text shown in the popup row.
    pub label: String,
    /// Exact text inserted when accepted.
    pub insert_text: String,
    /// Semantic completion kind for icon/tone/ranking.
    pub kind: CompletionKind,
    /// Optional compact metadata badge (e.g. `"HEAD"`, `"M"`, `"??"`, `"sig 9"`, `"current"`).
    pub detail: Option<String>,
    /// Short human-readable explanation.
    pub description: String,
    /// Provenance tag (e.g. `"git"`, `"SSH"`, `"Cargo.toml"`, `"package.json"`, `"Makefile"`).
    pub source_tag: &'static str,
    /// Whether accepting this candidate appends a trailing space.
    pub append_space: bool,
    /// Marks active/highlighted entries (e.g. current HEAD branch, current kube context).
    pub is_primary: bool,
}

impl DynamicCandidate {
    /// Converts this dynamic candidate into a [`CompletionItem`] with the caller's computed score.
    pub fn into_completion_item(self, score: i32) -> CompletionItem {
        CompletionItem::new(self.label, self.insert_text, self.kind)
            .with_optional_detail(self.detail)
            .with_description(self.description)
            .with_score(score)
            .with_source_tag(self.source_tag)
            .with_append_space(self.append_space)
            .with_common(self.is_primary)
    }
}

/// Result returned by [`DynamicProviderRegistry::query`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DynamicQueryResult {
    pub candidates: Arc<[DynamicCandidate]>,
    pub loading: bool,
}

/// Read-only flag metadata extracted from an installed Fish shell completion file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DynamicFlagHint {
    pub short: Option<String>,
    pub long: Option<String>,
    pub takes_value: bool,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct CacheKey {
    kind: DynamicProviderKind,
    scope: PathBuf,
}

#[derive(Debug)]
struct CachedDynamic {
    fetched_at: Instant,
    stale: bool,
    last_access: AtomicU64,
    candidates: Arc<[DynamicCandidate]>,
}

#[derive(Debug)]
struct BgJob {
    key: CacheKey,
    notify: Option<Arc<tokio::sync::Notify>>,
}

#[derive(Debug, Default)]
struct BgQueueState {
    /// Latest-wins pending job per provider kind so multi-source (`AnyOf`) refreshes run
    /// without cancelling each other while rapid CWD changes coalesce cleanly.
    pending: HashMap<DynamicProviderKind, BgJob>,
    active: HashSet<CacheKey>,
    closed: bool,
}

#[derive(Debug)]
struct BgShared {
    state: Mutex<BgQueueState>,
    condvar: Condvar,
}

/// TTL-cached registry of zero-subprocess dynamic live-context providers and read-only Fish
/// completion flag discovery.
#[derive(Debug)]
pub struct DynamicProviderRegistry {
    cache: Arc<RwLock<HashMap<CacheKey, CachedDynamic>>>,
    access_clock: Arc<AtomicU64>,
    revision: Arc<AtomicU64>,
    fish_cache: RwLock<HashMap<String, Arc<[DynamicFlagHint]>>>,
    bg_shared: Arc<BgShared>,
    bg_thread: Option<JoinHandle<()>>,
}

impl Default for DynamicProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DynamicProviderRegistry {
    fn drop(&mut self) {
        {
            let mut state = self.bg_shared.state.lock();
            state.closed = true;
            state.pending.clear();
        }
        self.bg_shared.condvar.notify_all();
        let _ = self.bg_thread.take();
    }
}

impl DynamicProviderRegistry {
    pub fn new() -> Self {
        Self {
            cache: Arc::new(RwLock::new(HashMap::new())),
            access_clock: Arc::new(AtomicU64::new(0)),
            revision: Arc::new(AtomicU64::new(0)),
            fish_cache: RwLock::new(HashMap::new()),
            bg_shared: Arc::new(BgShared {
                state: Mutex::new(BgQueueState::default()),
                condvar: Condvar::new(),
            }),
            bg_thread: None,
        }
    }

    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Marks all cached dynamic entries stale so callers keep instant results while refreshing
    /// asynchronously on next access (e.g. after command submission or CWD change).
    pub fn mark_all_stale(&self) {
        let mut guard = self.cache.write();
        let mut touched = false;
        for entry in guard.values_mut() {
            if !entry.stale {
                entry.stale = true;
                touched = true;
            }
        }
        if touched {
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Clears all cached dynamic entries and Fish flag caches.
    pub fn clear_cache(&self) {
        self.cache.write().clear();
        self.fish_cache.write().clear();
        self.bg_shared.state.lock().pending.clear();
        self.revision.fetch_add(1, Ordering::Release);
    }

    /// Queries a dynamic provider for `kind` under `cwd` and `env`.
    ///
    /// - Instant zero-I/O providers (`Signals`, `EnvVars`, `ShellCommands`) return immediately.
    /// - Fresh cache hits return in <10µs with `loading == false`.
    /// - Small local file providers (`allow_fast_sync == true`) resolve on the first frame when
    ///   target files are small (<= 256 KiB); `GitModifiedFiles` (subprocess) and `SystemdUnits`
    ///   NEVER block the UI thread and always run on the background worker + signal `notify`.
    pub fn query(
        &mut self,
        kind: DynamicProviderKind,
        cwd: Option<&str>,
        env: &SessionEnvSnapshot,
        allow_fast_sync: bool,
        notify: Option<&Arc<tokio::sync::Notify>>,
    ) -> DynamicQueryResult {
        match kind {
            DynamicProviderKind::Signals => {
                return DynamicQueryResult {
                    candidates: Arc::from(static_posix_signals()),
                    loading: false,
                };
            }
            DynamicProviderKind::EnvVars => {
                let style = default_env_style(env.shell);
                return DynamicQueryResult {
                    candidates: Arc::from(complete_env_vars(env, style)),
                    loading: false,
                };
            }
            DynamicProviderKind::ShellCommands => {
                return DynamicQueryResult {
                    candidates: Arc::from(complete_shell_commands(env)),
                    loading: false,
                };
            }
            _ => {}
        }

        // Local filesystem/git/project/ssh-config providers must NEVER leak local state into
        // remote SSH, WSL, or container sessions.
        if !env.is_local || env.is_remote_or_wsl {
            return DynamicQueryResult::default();
        }

        let Some(scope) = provider_scope_path(kind, cwd) else {
            return DynamicQueryResult::default();
        };
        let key = CacheKey { kind, scope };
        let ttl = ttl_for_kind(kind);
        let stale_ttl = ttl.saturating_mul(4);
        let now = Instant::now();

        let (cached_result, needs_refresh, is_miss) = {
            let guard = self.cache.read();
            if let Some(entry) = guard.get(&key) {
                let tick = self.access_clock.fetch_add(1, Ordering::Relaxed) + 1;
                entry.last_access.store(tick, Ordering::Relaxed);
                let age = now.duration_since(entry.fetched_at);
                if !entry.stale && age <= ttl {
                    return DynamicQueryResult {
                        candidates: Arc::clone(&entry.candidates),
                        loading: false,
                    };
                }
                if age <= stale_ttl {
                    (Arc::clone(&entry.candidates), true, false)
                } else {
                    (Arc::from([]), true, true)
                }
            } else {
                (Arc::from([]), true, true)
            }
        };

        // Fast sync fast-path for tiny local files so first-frame completions are instant.
        if is_miss && allow_fast_sync && can_fast_sync(kind, &key.scope) && !is_unc_path(&key.scope)
        {
            let candidates: Arc<[DynamicCandidate]> = Arc::from(compute_provider(kind, &key.scope));
            store_cached_dynamic(
                &self.cache,
                &self.access_clock,
                &self.revision,
                key,
                Arc::clone(&candidates),
                Instant::now(),
            );
            return DynamicQueryResult {
                candidates,
                loading: false,
            };
        }

        if needs_refresh {
            self.schedule_bg_job(key, notify);
        }

        DynamicQueryResult {
            candidates: cached_result,
            loading: needs_refresh,
        }
    }

    /// Synchronous query helper (primarily for deterministic unit tests and non-interactive paths).
    pub fn query_sync(
        &mut self,
        kind: DynamicProviderKind,
        cwd: Option<&str>,
        env: &SessionEnvSnapshot,
    ) -> Arc<[DynamicCandidate]> {
        match kind {
            DynamicProviderKind::Signals => return Arc::from(static_posix_signals()),
            DynamicProviderKind::EnvVars => {
                return Arc::from(complete_env_vars(env, default_env_style(env.shell)));
            }
            DynamicProviderKind::ShellCommands => {
                return Arc::from(complete_shell_commands(env));
            }
            _ => {}
        }
        let Some(scope) = provider_scope_path(kind, cwd) else {
            return Arc::from([]);
        };
        let key = CacheKey { kind, scope };
        let candidates: Arc<[DynamicCandidate]> = Arc::from(compute_provider(kind, &key.scope));
        store_cached_dynamic(
            &self.cache,
            &self.access_clock,
            &self.revision,
            key,
            Arc::clone(&candidates),
            Instant::now(),
        );
        candidates
    }

    /// Cached side-effect-free lookup of CLI flags from installed Fish completion scripts.
    ///
    /// NEVER executes `cmd` or any subprocess.
    pub fn lookup_external_flags(&self, cmd: &str) -> Arc<[DynamicFlagHint]> {
        if !is_safe_command_filename(cmd) {
            return Arc::from([]);
        }
        if let Some(cached) = self.fish_cache.read().get(cmd) {
            return Arc::clone(cached);
        }
        let parsed: Arc<[DynamicFlagHint]> = Arc::from(lookup_external_flags(cmd));
        let mut guard = self.fish_cache.write();
        if guard.len() >= MAX_FISH_CACHE_ENTRIES && !guard.contains_key(cmd) {
            guard.clear();
        }
        guard.insert(cmd.to_string(), Arc::clone(&parsed));
        parsed
    }

    fn ensure_bg_worker(&mut self) {
        if self.bg_thread.is_some() {
            return;
        }
        let cache = Arc::clone(&self.cache);
        let access_clock = Arc::clone(&self.access_clock);
        let revision = Arc::clone(&self.revision);
        let shared = Arc::clone(&self.bg_shared);

        if let Ok(handle) = std::thread::Builder::new()
            .name("pawsh-intellisense-dynamic".to_string())
            .spawn(move || {
                loop {
                    let job = {
                        let mut state = shared.state.lock();
                        while state.pending.is_empty() && !state.closed {
                            shared.condvar.wait(&mut state);
                        }
                        if state.closed && state.pending.is_empty() {
                            break;
                        }
                        let Some(next_kind) = state.pending.keys().next().copied() else {
                            continue;
                        };
                        let Some(job) = state.pending.remove(&next_kind) else {
                            continue;
                        };
                        state.active.insert(job.key.clone());
                        job
                    };

                    let candidates: Arc<[DynamicCandidate]> =
                        Arc::from(compute_provider(job.key.kind, &job.key.scope));
                    store_cached_dynamic(
                        &cache,
                        &access_clock,
                        &revision,
                        job.key.clone(),
                        candidates,
                        Instant::now(),
                    );

                    {
                        let mut state = shared.state.lock();
                        state.active.remove(&job.key);
                    }
                    if let Some(n) = job.notify {
                        n.notify_one();
                    }
                }
            })
        {
            self.bg_thread = Some(handle);
        }
    }

    fn schedule_bg_job(&mut self, key: CacheKey, notify: Option<&Arc<tokio::sync::Notify>>) {
        self.ensure_bg_worker();
        let mut state = self.bg_shared.state.lock();
        if state.closed || state.active.contains(&key) {
            return;
        }
        let kind = key.kind;
        state.pending.insert(
            kind,
            BgJob {
                key,
                notify: notify.cloned(),
            },
        );
        self.bg_shared.condvar.notify_one();
    }
}

fn ttl_for_kind(kind: DynamicProviderKind) -> Duration {
    match kind {
        DynamicProviderKind::GitBranches
        | DynamicProviderKind::GitTags
        | DynamicProviderKind::GitRemotes
        | DynamicProviderKind::GitRefs
        | DynamicProviderKind::GitStashes => GIT_TTL,
        DynamicProviderKind::GitModifiedFiles => GIT_STATUS_TTL,
        DynamicProviderKind::SshHosts => SSH_TTL,
        DynamicProviderKind::CargoPackages
        | DynamicProviderKind::CargoBins
        | DynamicProviderKind::CargoExamples
        | DynamicProviderKind::CargoFeatures
        | DynamicProviderKind::NpmScripts
        | DynamicProviderKind::MakeTargets
        | DynamicProviderKind::JustRecipes
        | DynamicProviderKind::DockerComposeServices => PROJECT_TTL,
        DynamicProviderKind::KubeContexts | DynamicProviderKind::KubeNamespaces => KUBE_TTL,
        DynamicProviderKind::SystemdUnits => SYSTEMD_TTL,
        DynamicProviderKind::Signals
        | DynamicProviderKind::EnvVars
        | DynamicProviderKind::ShellCommands => Duration::from_secs(0),
    }
}

fn provider_scope_path(kind: DynamicProviderKind, cwd: Option<&str>) -> Option<PathBuf> {
    match kind {
        DynamicProviderKind::GitBranches
        | DynamicProviderKind::GitTags
        | DynamicProviderKind::GitRemotes
        | DynamicProviderKind::GitRefs
        | DynamicProviderKind::GitModifiedFiles
        | DynamicProviderKind::GitStashes
        | DynamicProviderKind::CargoPackages
        | DynamicProviderKind::CargoBins
        | DynamicProviderKind::CargoExamples
        | DynamicProviderKind::CargoFeatures
        | DynamicProviderKind::NpmScripts
        | DynamicProviderKind::MakeTargets
        | DynamicProviderKind::JustRecipes
        | DynamicProviderKind::DockerComposeServices => resolve_cwd_path(cwd),
        DynamicProviderKind::SshHosts
        | DynamicProviderKind::KubeContexts
        | DynamicProviderKind::KubeNamespaces
        | DynamicProviderKind::SystemdUnits
        | DynamicProviderKind::Signals
        | DynamicProviderKind::EnvVars
        | DynamicProviderKind::ShellCommands => Some(PathBuf::new()),
    }
}

fn can_fast_sync(kind: DynamicProviderKind, scope: &Path) -> bool {
    match kind {
        // NEVER run subprocesses or system-wide systemd scans synchronously on UI thread.
        DynamicProviderKind::GitModifiedFiles | DynamicProviderKind::SystemdUnits => false,
        DynamicProviderKind::GitBranches
        | DynamicProviderKind::GitTags
        | DynamicProviderKind::GitRemotes
        | DynamicProviderKind::GitRefs
        | DynamicProviderKind::GitStashes => find_git_repo_paths(scope).is_some_and(|repo| {
            file_is_small_or_absent(&repo.common_dir.join("packed-refs"))
                && file_is_small_or_absent(&repo.common_dir.join("config"))
        }),
        DynamicProviderKind::SshHosts => dirs::home_dir().is_some_and(|home| {
            let ssh = home.join(".ssh");
            file_is_small_or_absent(&ssh.join("config"))
                && file_is_small_or_absent(&ssh.join("known_hosts"))
        }),
        DynamicProviderKind::CargoPackages
        | DynamicProviderKind::CargoBins
        | DynamicProviderKind::CargoExamples
        | DynamicProviderKind::CargoFeatures => {
            find_ancestor_file(scope, &["Cargo.toml"]).is_some_and(|p| file_is_small_or_absent(&p))
        }
        DynamicProviderKind::NpmScripts => find_ancestor_file(scope, &["package.json"])
            .is_some_and(|p| file_is_small_or_absent(&p)),
        DynamicProviderKind::MakeTargets => {
            find_ancestor_file(scope, &["GNUmakefile", "Makefile", "makefile"])
                .is_some_and(|p| file_is_small_or_absent(&p))
        }
        DynamicProviderKind::JustRecipes => {
            find_ancestor_file(scope, &["justfile", "Justfile", ".justfile"])
                .is_some_and(|p| file_is_small_or_absent(&p))
        }
        DynamicProviderKind::DockerComposeServices => find_ancestor_file(
            scope,
            &[
                "compose.yaml",
                "compose.yml",
                "docker-compose.yaml",
                "docker-compose.yml",
            ],
        )
        .is_some_and(|p| file_is_small_or_absent(&p)),
        DynamicProviderKind::KubeContexts | DynamicProviderKind::KubeNamespaces => {
            resolve_kubeconfig_paths()
                .iter()
                .all(|p| file_is_small_or_absent(p))
        }
        DynamicProviderKind::Signals
        | DynamicProviderKind::EnvVars
        | DynamicProviderKind::ShellCommands => true,
    }
}

fn file_is_small_or_absent(path: &Path) -> bool {
    match fs::metadata(path) {
        Ok(meta) => meta.len() <= MAX_FAST_SYNC_FILE_BYTES,
        Err(_) => true,
    }
}

fn is_unc_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    s.starts_with("\\\\") || s.starts_with("//")
}

fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(max_bytes).read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

fn store_cached_dynamic(
    cache: &Arc<RwLock<HashMap<CacheKey, CachedDynamic>>>,
    access_clock: &Arc<AtomicU64>,
    revision: &Arc<AtomicU64>,
    key: CacheKey,
    candidates: Arc<[DynamicCandidate]>,
    now: Instant,
) {
    let tick = access_clock.fetch_add(1, Ordering::Relaxed) + 1;
    let mut guard = cache.write();

    if !guard.contains_key(&key) && guard.len() >= MAX_CACHE_ENTRIES {
        let oldest = guard
            .iter()
            .min_by_key(|(_, v)| v.last_access.load(Ordering::Relaxed))
            .map(|(k, _)| k.clone());
        if let Some(evict) = oldest {
            guard.remove(&evict);
        }
    }

    let unchanged = guard
        .get(&key)
        .is_some_and(|prev| !prev.stale && prev.candidates == candidates);
    guard.insert(
        key,
        CachedDynamic {
            fetched_at: now,
            stale: false,
            last_access: AtomicU64::new(tick),
            candidates,
        },
    );
    if !unchanged {
        revision.fetch_add(1, Ordering::Release);
    }
}

fn compute_provider(kind: DynamicProviderKind, scope: &Path) -> Vec<DynamicCandidate> {
    match kind {
        DynamicProviderKind::GitBranches => collect_git_branches(scope),
        DynamicProviderKind::GitTags => collect_git_tags(scope),
        DynamicProviderKind::GitRemotes => collect_git_remotes(scope),
        DynamicProviderKind::GitRefs => collect_git_refs(scope),
        DynamicProviderKind::GitStashes => collect_git_stashes(scope),
        DynamicProviderKind::GitModifiedFiles => collect_git_modified_files(scope),
        DynamicProviderKind::SshHosts => collect_default_ssh_hosts(),
        DynamicProviderKind::CargoPackages => collect_cargo_packages(scope),
        DynamicProviderKind::CargoBins => collect_cargo_bins(scope),
        DynamicProviderKind::CargoExamples => collect_cargo_examples(scope),
        DynamicProviderKind::CargoFeatures => collect_cargo_features(scope),
        DynamicProviderKind::NpmScripts => collect_npm_scripts(scope),
        DynamicProviderKind::MakeTargets => collect_make_targets(scope),
        DynamicProviderKind::JustRecipes => collect_just_recipes(scope),
        DynamicProviderKind::DockerComposeServices => collect_docker_compose_services(scope),
        DynamicProviderKind::KubeContexts => collect_default_kube_contexts(),
        DynamicProviderKind::KubeNamespaces => collect_default_kube_namespaces(),
        DynamicProviderKind::SystemdUnits => collect_default_systemd_units(),
        DynamicProviderKind::Signals => static_posix_signals(),
        DynamicProviderKind::EnvVars | DynamicProviderKind::ShellCommands => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// 1. Git Live-State Providers (Zero-Subprocess + Bounded Async Status)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct GitRepoPaths {
    work_tree: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
}

/// Walks `start` and ancestors locating `.git` directory OR worktree/submodule `.git` file.
fn find_git_repo_paths(start: &Path) -> Option<GitRepoPaths> {
    let mut cur = Some(start);
    let mut depth = 0usize;
    while let Some(dir) = cur {
        if depth >= MAX_ANCESTOR_DEPTH {
            break;
        }
        depth += 1;
        let dot_git = dir.join(".git");
        if let Ok(meta) = fs::metadata(&dot_git) {
            if meta.is_dir() {
                return Some(GitRepoPaths {
                    work_tree: dir.to_path_buf(),
                    git_dir: dot_git.clone(),
                    common_dir: dot_git,
                });
            }
            if meta.is_file()
                && let Some(content) = read_bounded_utf8(&dot_git, 8 * 1024)
                && let Some(raw_gitdir) = parse_gitdir_pointer(&content)
            {
                let git_dir = if Path::new(&raw_gitdir).is_absolute() {
                    PathBuf::from(raw_gitdir)
                } else {
                    dir.join(raw_gitdir)
                };
                let common_dir = resolve_git_commondir(&git_dir);
                return Some(GitRepoPaths {
                    work_tree: dir.to_path_buf(),
                    git_dir,
                    common_dir,
                });
            }
        }
        cur = dir.parent();
    }
    None
}

fn parse_gitdir_pointer(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("gitdir:") {
            let path = rest.trim();
            if !path.is_empty() {
                return Some(path.to_string());
            }
        }
    }
    None
}

fn resolve_git_commondir(git_dir: &Path) -> PathBuf {
    let commondir_file = git_dir.join("commondir");
    if let Some(content) = read_bounded_utf8(&commondir_file, 4 * 1024) {
        let rel = content.trim();
        if !rel.is_empty() {
            let p = Path::new(rel);
            return if p.is_absolute() {
                p.to_path_buf()
            } else {
                git_dir.join(p)
            };
        }
    }
    git_dir.to_path_buf()
}

fn read_head_branch(git_dir: &Path) -> Option<String> {
    let content = read_bounded_utf8(&git_dir.join("HEAD"), 4 * 1024)?;
    let trimmed = content.trim();
    trimmed
        .strip_prefix("ref: refs/heads/")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn walk_git_ref_dir(base: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    if depth > 8 || out.len() >= MAX_GIT_REFS_SCAN {
        return;
    }
    let Ok(read_dir) = fs::read_dir(base) else {
        return;
    };
    for entry in read_dir.flatten() {
        if out.len() >= MAX_GIT_REFS_SCAN {
            break;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let full_name = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let path = entry.path();
        if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
            walk_git_ref_dir(&path, &full_name, depth + 1, out);
        } else {
            out.push(full_name);
        }
    }
}

fn read_packed_refs_with_prefix(common_dir: &Path, ref_prefix: &str, out: &mut Vec<String>) {
    let Some(content) = read_bounded_utf8(&common_dir.join("packed-refs"), MAX_READ_FILE_BYTES)
    else {
        return;
    };
    for line in content.lines() {
        if out.len() >= MAX_GIT_REFS_SCAN {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('^') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let _oid = parts.next();
        if let Some(ref_name) = parts.next()
            && let Some(short) = ref_name.strip_prefix(ref_prefix)
            && !short.is_empty()
        {
            out.push(short.to_string());
        }
    }
}

pub fn collect_git_branches(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let head_branch = read_head_branch(&repo.git_dir);
    let mut raw = Vec::new();
    walk_git_ref_dir(&repo.common_dir.join("refs").join("heads"), "", 0, &mut raw);
    read_packed_refs_with_prefix(&repo.common_dir, "refs/heads/", &mut raw);
    if let Some(ref head) = head_branch {
        raw.push(head.clone());
    }

    let mut seen = HashSet::new();
    let mut branches = Vec::new();
    for name in raw {
        if seen.insert(name.clone()) {
            branches.push(name);
        }
    }
    branches.sort_by(|a, b| {
        let a_head = head_branch.as_deref() == Some(a.as_str());
        let b_head = head_branch.as_deref() == Some(b.as_str());
        b_head.cmp(&a_head).then_with(|| a.cmp(b))
    });

    branches
        .into_iter()
        .map(|branch| {
            let is_head = head_branch.as_deref() == Some(branch.as_str());
            DynamicCandidate {
                label: branch.clone(),
                insert_text: branch,
                kind: CompletionKind::GitRef,
                detail: Some(if is_head { "HEAD" } else { "branch" }.to_string()),
                description: if is_head {
                    "Current git branch".to_string()
                } else {
                    "Git branch".to_string()
                },
                source_tag: "git",
                append_space: true,
                is_primary: is_head,
            }
        })
        .collect()
}

pub fn collect_git_tags(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let mut raw = Vec::new();
    walk_git_ref_dir(&repo.common_dir.join("refs").join("tags"), "", 0, &mut raw);
    read_packed_refs_with_prefix(&repo.common_dir, "refs/tags/", &mut raw);

    let mut seen = HashSet::new();
    let mut tags: Vec<String> = raw
        .into_iter()
        .filter(|name| seen.insert(name.clone()))
        .collect();
    // Reverse alphabetical often puts newest semver tags (`v2.0` before `v1.0`) near top.
    tags.sort_by(|a, b| b.cmp(a));

    tags.into_iter()
        .map(|tag| DynamicCandidate {
            label: tag.clone(),
            insert_text: tag,
            kind: CompletionKind::GitRef,
            detail: Some("tag".to_string()),
            description: "Git tag".to_string(),
            source_tag: "git",
            append_space: true,
            is_primary: false,
        })
        .collect()
}

pub fn collect_git_remotes(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&repo.common_dir.join("config"), MAX_READ_FILE_BYTES)
    else {
        return Vec::new();
    };
    parse_git_config_remotes(&content)
}

pub fn parse_git_config_remotes(content: &str) -> Vec<DynamicCandidate> {
    let mut remotes: Vec<(String, Option<String>)> = Vec::new();
    let mut current_idx: Option<usize> = None;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            current_idx = None;
            let inner = line[1..line.len() - 1].trim();
            if let Some(rest) = inner.strip_prefix("remote")
                && let Some(after_ws) = rest.strip_prefix(char::is_whitespace)
            {
                let name = after_ws.trim().trim_matches('"');
                if !name.is_empty() {
                    if let Some(existing) = remotes.iter().position(|(n, _)| n == name) {
                        current_idx = Some(existing);
                    } else {
                        remotes.push((name.to_string(), None));
                        current_idx = Some(remotes.len() - 1);
                    }
                }
            }
            continue;
        }
        if let Some(idx) = current_idx
            && let Some((key, val)) = line.split_once('=')
            && key.trim().eq_ignore_ascii_case("url")
            && remotes[idx].1.is_none()
        {
            let url = val.trim();
            if !url.is_empty() {
                remotes[idx].1 = Some(url.to_string());
            }
        }
    }

    remotes
        .into_iter()
        .map(|(name, url)| {
            let is_origin = name == "origin";
            DynamicCandidate {
                label: name.clone(),
                insert_text: name,
                kind: CompletionKind::GitRef,
                detail: Some("remote".to_string()),
                description: url.unwrap_or_else(|| "Git remote".to_string()),
                source_tag: "git",
                append_space: true,
                is_primary: is_origin,
            }
        })
        .collect()
}

pub fn collect_git_refs(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let head_branch = read_head_branch(&repo.git_dir);
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for cand in collect_git_branches(cwd) {
        if seen.insert(cand.label.clone()) {
            out.push(cand);
        }
    }
    if seen.insert("HEAD".to_string()) {
        let desc =
            head_branch.map_or_else(|| "Detached HEAD".to_string(), |b| format!("HEAD -> {b}"));
        out.push(DynamicCandidate {
            label: "HEAD".to_string(),
            insert_text: "HEAD".to_string(),
            kind: CompletionKind::GitRef,
            detail: Some("ref".to_string()),
            description: desc,
            source_tag: "git",
            append_space: true,
            is_primary: true,
        });
    }
    for cand in collect_git_tags(cwd) {
        if seen.insert(cand.label.clone()) {
            out.push(cand);
        }
    }
    for cand in collect_git_remotes(cwd) {
        if seen.insert(cand.label.clone()) {
            out.push(cand);
        }
    }
    out
}

pub fn collect_git_stashes(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };
    let stash_log = repo.common_dir.join("logs").join("refs").join("stash");
    let content = read_bounded_utf8(&stash_log, MAX_READ_FILE_BYTES).or_else(|| {
        if repo.git_dir == repo.common_dir {
            None
        } else {
            read_bounded_utf8(
                &repo.git_dir.join("logs").join("refs").join("stash"),
                MAX_READ_FILE_BYTES,
            )
        }
    });
    let Some(content) = content else {
        return Vec::new();
    };
    parse_git_stash_reflog(&content)
}

pub fn parse_git_stash_reflog(content: &str) -> Vec<DynamicCandidate> {
    let lines: Vec<&str> = content.lines().filter(|l| !l.trim().is_empty()).collect();
    lines
        .iter()
        .rev()
        .enumerate()
        .take(64)
        .map(|(idx, line)| {
            let msg = line
                .split_once('\t')
                .map_or("Git stash entry", |(_, m)| m.trim());
            let label = format!("stash@{{{idx}}}");
            DynamicCandidate {
                label: label.clone(),
                insert_text: label,
                kind: CompletionKind::GitRef,
                detail: Some("stash".to_string()),
                description: truncate_preview(msg, 80),
                source_tag: "git",
                append_space: true,
                is_primary: idx == 0,
            }
        })
        .collect()
}

/// Executes bounded `git --no-optional-locks status --porcelain=v1` with a 300ms hard timeout.
///
/// Only invoked from background threads (or explicit sync tests), NEVER on the GPUI UI thread.
pub fn collect_git_modified_files(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(repo) = find_git_repo_paths(cwd) else {
        return Vec::new();
    };

    let mut cmd = Command::new("git");
    cmd.args(["--no-optional-locks", "status", "--porcelain=v1"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let Ok(mut child) = cmd.spawn() else {
        return Vec::new();
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };

    let (tx, rx) = mpsc::channel::<Vec<u8>>();
    let _ = std::thread::Builder::new()
        .name("pawsh-git-status-reader".to_string())
        .spawn(move || {
            let mut buf = Vec::with_capacity(4096);
            let _ = (&mut stdout)
                .take(MAX_GIT_STATUS_BYTES as u64)
                .read_to_end(&mut buf);
            let _ = tx.send(buf);
        });

    let raw_bytes = if let Ok(bytes) = rx.recv_timeout(GIT_STATUS_TIMEOUT) {
        let _ = child.wait();
        bytes
    } else {
        let _ = child.kill();
        let _ = child.wait();
        return Vec::new();
    };

    let text = String::from_utf8_lossy(&raw_bytes);
    parse_git_status_porcelain_for_cwd(&text, Some((&repo.work_tree, cwd)))
}

/// Relativizes a repo-root-relative POSIX path from `git status --porcelain=v1` against `cwd`.
pub fn relativize_git_repo_path(repo_rel_path: &str, repo_root: &Path, cwd: &Path) -> String {
    let cwd_rel_owned = cwd
        .strip_prefix(repo_root)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            let canon_root = fs::canonicalize(repo_root).ok()?;
            let canon_cwd = fs::canonicalize(cwd).ok()?;
            canon_cwd
                .strip_prefix(&canon_root)
                .ok()
                .map(Path::to_path_buf)
        });
    let Some(cwd_rel) = cwd_rel_owned else {
        return repo_rel_path.to_string();
    };
    let cwd_parts: Vec<String> = cwd_rel
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(os) => Some(os.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if cwd_parts.is_empty() {
        return repo_rel_path.to_string();
    }

    let trailing_slash = repo_rel_path.ends_with('/');
    let target_parts: Vec<&str> = repo_rel_path
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    if target_parts.is_empty() {
        return repo_rel_path.to_string();
    }

    let mut common = 0usize;
    while common < cwd_parts.len() && common < target_parts.len() {
        let eq = if cfg!(windows) {
            cwd_parts[common].eq_ignore_ascii_case(target_parts[common])
        } else {
            cwd_parts[common] == target_parts[common]
        };
        if !eq {
            break;
        }
        common += 1;
    }

    let up_count = cwd_parts.len() - common;
    let mut out_parts: Vec<&str> = Vec::with_capacity(up_count + (target_parts.len() - common));
    out_parts.extend(std::iter::repeat_n("..", up_count));
    out_parts.extend_from_slice(&target_parts[common..]);
    let mut joined = out_parts.join("/");
    if trailing_slash && !joined.is_empty() && !joined.ends_with('/') {
        joined.push('/');
    }
    if joined.is_empty() {
        repo_rel_path.to_string()
    } else {
        joined
    }
}

/// Parses `git status --porcelain=v1` stdout into [`DynamicCandidate`]s with status badges.
pub fn parse_git_status_porcelain(output: &str) -> Vec<DynamicCandidate> {
    parse_git_status_porcelain_for_cwd(output, None)
}

/// Parses `git status --porcelain=v1` stdout into [`DynamicCandidate`]s, optionally relativizing
/// repo-root-relative paths against `(repo_root, cwd)`.
pub fn parse_git_status_porcelain_for_cwd(
    output: &str,
    repo_and_cwd: Option<(&Path, &Path)>,
) -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    for line in output.lines() {
        if line.len() < 4
            || !line.is_char_boundary(2)
            || !line.is_char_boundary(3)
            || line.as_bytes()[2] != b' '
        {
            continue;
        }
        let status_raw = &line[..2];
        let rest = line[3..].trim();
        if rest.is_empty() {
            continue;
        }
        let path_part = if let Some((_, new_path)) = rest.split_once(" -> ") {
            new_path.trim()
        } else {
            rest
        };
        let cleaned = path_part.trim_matches('"');
        if cleaned.is_empty() {
            continue;
        }
        let display_path = match repo_and_cwd {
            Some((root, cwd)) => relativize_git_repo_path(cleaned, root, cwd),
            None => cleaned.to_string(),
        };
        let badge = status_raw.trim().to_string();
        let description = match status_raw {
            "??" => "Untracked file",
            "M " => "Staged modification",
            " M" => "Modified file",
            "MM" => "Staged & modified",
            "A " | "AM" => "Staged new file",
            "D " | " D" => "Deleted file",
            "R " | "RM" => "Renamed file",
            "UU" | "AA" | "DD" => "Merge conflict",
            _ => "Changed git file",
        };
        out.push(DynamicCandidate {
            label: display_path.clone(),
            insert_text: display_path,
            kind: CompletionKind::File,
            detail: (!badge.is_empty()).then_some(badge),
            description: description.to_string(),
            source_tag: "git",
            append_space: true,
            is_primary: status_raw != "??",
        });
    }
    out
}

// ---------------------------------------------------------------------------
// 2. SSH Hosts (`~/.ssh/config` + `Include` + `~/.ssh/known_hosts`)
// ---------------------------------------------------------------------------

fn collect_default_ssh_hosts() -> Vec<DynamicCandidate> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let ssh_dir = home.join(".ssh");
    parse_ssh_hosts_from_paths(&ssh_dir.join("config"), Some(&ssh_dir.join("known_hosts")))
}

#[derive(Default)]
struct SshHostMeta {
    hostname: Option<String>,
    user: Option<String>,
    port: Option<String>,
}

/// Parses an SSH config file (following `Include` directives with cycle protection and skipping
/// wildcards) plus an optional `known_hosts` file (skipping hashed `|1|` entries).
pub fn parse_ssh_hosts_from_paths(
    config_path: &Path,
    known_hosts_path: Option<&Path>,
) -> Vec<DynamicCandidate> {
    let mut order: Vec<String> = Vec::new();
    let mut meta_map: HashMap<String, SshHostMeta> = HashMap::new();
    let mut visited: HashSet<PathBuf> = HashSet::new();

    let base_ssh_dir = config_path.parent().unwrap_or_else(|| Path::new("."));
    parse_ssh_config_recursive(
        config_path,
        base_ssh_dir,
        0,
        &mut visited,
        &mut order,
        &mut meta_map,
    );

    let mut out = Vec::with_capacity(order.len() + 16);
    let mut seen: HashSet<String> = HashSet::new();

    for alias in order {
        if !seen.insert(alias.clone()) {
            continue;
        }
        let meta = meta_map.get(&alias);
        let detail = meta.and_then(format_ssh_meta_detail);
        let description = detail
            .as_ref()
            .map_or_else(|| "SSH config host".to_string(), |d| format!("SSH • {d}"));
        out.push(DynamicCandidate {
            label: alias.clone(),
            insert_text: alias,
            kind: CompletionKind::Host,
            detail,
            description,
            source_tag: "SSH",
            append_space: true,
            is_primary: true,
        });
    }

    if let Some(kh_path) = known_hosts_path
        && let Some(content) = read_bounded_utf8(kh_path, MAX_READ_FILE_BYTES)
    {
        for host in parse_known_hosts_text(&content) {
            if seen.insert(host.clone()) {
                out.push(DynamicCandidate {
                    label: host.clone(),
                    insert_text: host,
                    kind: CompletionKind::Host,
                    detail: Some("known_hosts".to_string()),
                    description: "Known SSH host".to_string(),
                    source_tag: "SSH",
                    append_space: true,
                    is_primary: false,
                });
            }
        }
    }

    out
}

fn format_ssh_meta_detail(meta: &SshHostMeta) -> Option<String> {
    let mut parts = String::new();
    if let Some(ref user) = meta.user {
        parts.push_str(user);
        parts.push('@');
    }
    if let Some(ref hn) = meta.hostname {
        parts.push_str(hn);
    } else if parts.ends_with('@') {
        parts.pop();
    }
    if let Some(ref port) = meta.port
        && port != "22"
        && !parts.is_empty()
    {
        parts.push(':');
        parts.push_str(port);
    }
    (!parts.is_empty()).then_some(parts)
}

fn parse_ssh_config_recursive(
    path: &Path,
    base_ssh_dir: &Path,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    order: &mut Vec<String>,
    meta_map: &mut HashMap<String, SshHostMeta>,
) {
    if depth > MAX_SSH_INCLUDE_DEPTH {
        return;
    }
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canonical) {
        return;
    }
    let Some(content) = read_bounded_utf8(path, MAX_READ_FILE_BYTES) else {
        return;
    };

    let mut active_hosts: Vec<String> = Vec::new();
    for raw_line in content.lines() {
        let stripped = strip_hash_comment(raw_line).trim();
        if stripped.is_empty() {
            continue;
        }
        let Some((keyword, value)) = split_ssh_directive(stripped) else {
            continue;
        };
        if keyword.eq_ignore_ascii_case("include") {
            for pat in split_ssh_patterns(value) {
                for inc_path in expand_ssh_include_pattern(&pat, base_ssh_dir) {
                    parse_ssh_config_recursive(
                        &inc_path,
                        base_ssh_dir,
                        depth + 1,
                        visited,
                        order,
                        meta_map,
                    );
                }
            }
        } else if keyword.eq_ignore_ascii_case("host") {
            active_hosts.clear();
            for pat in split_ssh_patterns(value) {
                if pat.is_empty() || pat.contains('*') || pat.contains('?') || pat.starts_with('!')
                {
                    continue;
                }
                if !meta_map.contains_key(&pat) {
                    order.push(pat.clone());
                    meta_map.insert(pat.clone(), SshHostMeta::default());
                }
                active_hosts.push(pat);
            }
        } else if keyword.eq_ignore_ascii_case("match") {
            active_hosts.clear();
        } else if keyword.eq_ignore_ascii_case("hostname") {
            let val = value.trim_matches('"');
            for h in &active_hosts {
                if let Some(m) = meta_map.get_mut(h)
                    && m.hostname.is_none()
                {
                    m.hostname = Some(val.to_string());
                }
            }
        } else if keyword.eq_ignore_ascii_case("user") {
            let val = value.trim_matches('"');
            for h in &active_hosts {
                if let Some(m) = meta_map.get_mut(h)
                    && m.user.is_none()
                {
                    m.user = Some(val.to_string());
                }
            }
        } else if keyword.eq_ignore_ascii_case("port") {
            let val = value.trim_matches('"');
            for h in &active_hosts {
                if let Some(m) = meta_map.get_mut(h)
                    && m.port.is_none()
                {
                    m.port = Some(val.to_string());
                }
            }
        }
    }
}

fn split_ssh_directive(line: &str) -> Option<(&str, &str)> {
    let first_ws = line.find(char::is_whitespace);
    let first_eq = line.find('=');
    let split_idx = match (first_ws, first_eq) {
        (Some(w), Some(e)) => w.min(e),
        (Some(w), None) => w,
        (None, Some(e)) => e,
        (None, None) => return None,
    };
    let key = line[..split_idx].trim();
    let val = line[split_idx + 1..]
        .trim_start_matches([' ', '\t', '='])
        .trim();
    if key.is_empty() || val.is_empty() {
        None
    } else {
        Some((key, val))
    }
}

fn split_ssh_patterns(val: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in val.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn expand_ssh_include_pattern(pattern: &str, base_ssh_dir: &Path) -> Vec<PathBuf> {
    let expanded = if let Some(rest) = pattern
        .strip_prefix("~/")
        .or_else(|| pattern.strip_prefix("~\\"))
    {
        if let Some(home) = dirs::home_dir() {
            home.join(rest)
        } else {
            return Vec::new();
        }
    } else {
        let p = Path::new(pattern);
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            base_ssh_dir.join(p)
        }
    };

    let pat_str = expanded.to_string_lossy();
    if !pat_str.contains('*') && !pat_str.contains('?') {
        return vec![expanded];
    }

    let Some(parent) = expanded.parent() else {
        return Vec::new();
    };
    let Some(file_pat) = expanded.file_name().and_then(|s| s.to_str()) else {
        return Vec::new();
    };
    let Ok(read_dir) = fs::read_dir(parent) else {
        return Vec::new();
    };
    let mut matched: Vec<PathBuf> = read_dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if glob_match_ci(file_pat, &name) && e.file_type().is_ok_and(|ft| ft.is_file()) {
                Some(e.path())
            } else {
                None
            }
        })
        .collect();
    matched.sort();
    matched
}

/// Parses non-hashed hostnames from an OpenSSH `known_hosts` file.
pub fn parse_known_hosts_text(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('@') {
            continue;
        }
        let Some(host_field) = line.split_whitespace().next() else {
            continue;
        };
        if host_field.starts_with("|1|") {
            continue;
        }
        for raw_host in host_field.split(',') {
            let trimmed = raw_host.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('!')
                || trimmed.contains('*')
                || trimmed.contains('?')
            {
                continue;
            }
            let host = if let Some(after_open) = trimmed.strip_prefix('[') {
                after_open.split_once(']').map_or(trimmed, |(h, _)| h)
            } else {
                trimmed
            };
            if !host.is_empty() && seen.insert(host.to_string()) {
                out.push(host.to_string());
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------
// 3. Project Target Providers (Cargo, npm, Make, just, Docker Compose)
// ---------------------------------------------------------------------------

fn find_ancestor_file(start: &Path, filenames: &[&str]) -> Option<PathBuf> {
    let mut cur = Some(start);
    let mut depth = 0usize;
    while let Some(dir) = cur {
        if depth >= MAX_ANCESTOR_DEPTH {
            break;
        }
        depth += 1;
        for name in filenames {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        cur = dir.parent();
    }
    None
}

#[derive(Default)]
struct ParsedCargoToml {
    package_name: Option<String>,
    workspace_members: Vec<String>,
    workspace_excludes: Vec<String>,
    bins: Vec<String>,
    examples: Vec<String>,
    features: Vec<(String, String)>,
}

fn parse_cargo_toml_lightweight(content: &str) -> ParsedCargoToml {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        Other,
        Package,
        Workspace,
        Bin,
        Example,
        Features,
    }

    let mut parsed = ParsedCargoToml::default();
    let mut section = Section::Other;
    let mut collecting_array: Option<&str> = None; // "members" or "exclude"
    let mut array_buf = String::new();

    for raw_line in content.lines() {
        let line = strip_hash_comment(raw_line).trim();
        if line.is_empty() {
            continue;
        }

        if let Some(target_key) = collecting_array {
            array_buf.push(' ');
            array_buf.push_str(line);
            if line.contains(']') {
                let items = extract_quoted_strings(&array_buf);
                if target_key == "members" {
                    parsed.workspace_members.extend(items);
                } else {
                    parsed.workspace_excludes.extend(items);
                }
                collecting_array = None;
                array_buf.clear();
            }
            continue;
        }

        if line.starts_with("[[") && line.ends_with("]]") {
            let hdr = line[2..line.len() - 2].trim();
            section = match hdr {
                "bin" => Section::Bin,
                "example" => Section::Example,
                _ => Section::Other,
            };
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let hdr = line[1..line.len() - 1].trim();
            section = match hdr {
                "package" => Section::Package,
                "workspace" => Section::Workspace,
                "features" => Section::Features,
                _ => Section::Other,
            };
            continue;
        }

        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().trim_matches(['"', '\'']);
        let val = raw_val.trim();

        match section {
            Section::Package if key == "name" => {
                if let Some(name) = extract_first_quoted(val) {
                    parsed.package_name = Some(name);
                }
            }
            Section::Bin if key == "name" => {
                if let Some(name) = extract_first_quoted(val) {
                    parsed.bins.push(name);
                }
            }
            Section::Example if key == "name" => {
                if let Some(name) = extract_first_quoted(val) {
                    parsed.examples.push(name);
                }
            }
            Section::Workspace if key == "members" || key == "exclude" => {
                if val.contains(']') {
                    let items = extract_quoted_strings(val);
                    if key == "members" {
                        parsed.workspace_members.extend(items);
                    } else {
                        parsed.workspace_excludes.extend(items);
                    }
                } else if val.starts_with('[') {
                    collecting_array = Some(if key == "members" {
                        "members"
                    } else {
                        "exclude"
                    });
                    array_buf.clear();
                    array_buf.push_str(val);
                }
            }
            Section::Features if !key.is_empty() => {
                parsed
                    .features
                    .push((key.to_string(), truncate_preview(val, 64)));
            }
            _ => {}
        }
    }

    parsed
}

fn find_workspace_cargo_toml(start: &Path) -> Option<(PathBuf, ParsedCargoToml)> {
    let mut cur = Some(start);
    let mut depth = 0usize;
    let mut nearest: Option<(PathBuf, ParsedCargoToml)> = None;
    while let Some(dir) = cur {
        if depth >= MAX_ANCESTOR_DEPTH {
            break;
        }
        depth += 1;
        let candidate = dir.join("Cargo.toml");
        if candidate.is_file()
            && let Some(text) = read_bounded_utf8(&candidate, MAX_READ_FILE_BYTES)
        {
            let parsed = parse_cargo_toml_lightweight(&text);
            if !parsed.workspace_members.is_empty() {
                return Some((candidate, parsed));
            }
            if nearest.is_none() {
                nearest = Some((candidate, parsed));
            }
        }
        cur = dir.parent();
    }
    nearest
}

fn expand_workspace_member_dirs(
    ws_root: &Path,
    members: &[String],
    excludes: &[String],
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    for pat in members {
        if dirs.len() >= 128 {
            break;
        }
        if let Some(prefix) = pat.strip_suffix("/*").or_else(|| pat.strip_suffix("\\*")) {
            let parent = ws_root.join(prefix);
            if let Ok(rd) = fs::read_dir(&parent) {
                let mut children: Vec<PathBuf> = rd
                    .flatten()
                    .filter(|e| e.file_type().is_ok_and(|ft| ft.is_dir()))
                    .map(|e| e.path())
                    .collect();
                children.sort();
                for child in children {
                    let rel = child
                        .strip_prefix(ws_root)
                        .map_or_default(|p| p.to_string_lossy().replace('\\', "/"));
                    if !excludes.iter().any(|ex| ex == &rel) && child.join("Cargo.toml").is_file() {
                        dirs.push(child);
                    }
                }
            }
        } else if !excludes.iter().any(|ex| ex == pat) {
            let p = ws_root.join(pat);
            if p.join("Cargo.toml").is_file() {
                dirs.push(p);
            }
        }
    }
    dirs
}

pub fn collect_cargo_packages(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some((manifest_path, parsed)) = find_workspace_cargo_toml(cwd) else {
        return Vec::new();
    };
    let root_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Some(pkg) = parsed.package_name
        && seen.insert(pkg.clone())
    {
        out.push(DynamicCandidate {
            label: pkg.clone(),
            insert_text: pkg,
            kind: CompletionKind::Target,
            detail: Some("package".to_string()),
            description: "Cargo package".to_string(),
            source_tag: "Cargo.toml",
            append_space: true,
            is_primary: true,
        });
    }

    for member_dir in expand_workspace_member_dirs(
        root_dir,
        &parsed.workspace_members,
        &parsed.workspace_excludes,
    ) {
        if let Some(text) =
            read_bounded_utf8(&member_dir.join("Cargo.toml"), MAX_FAST_SYNC_FILE_BYTES)
        {
            let member = parse_cargo_toml_lightweight(&text);
            if let Some(name) = member.package_name
                && seen.insert(name.clone())
            {
                let rel = member_dir
                    .strip_prefix(root_dir)
                    .map_or_default(|p| p.to_string_lossy().replace('\\', "/"));
                out.push(DynamicCandidate {
                    label: name.clone(),
                    insert_text: name,
                    kind: CompletionKind::Target,
                    detail: Some("member".to_string()),
                    description: if rel.is_empty() {
                        "Workspace member".to_string()
                    } else {
                        format!("Workspace member ({rel})")
                    },
                    source_tag: "Cargo.toml",
                    append_space: true,
                    is_primary: false,
                });
            }
        }
    }
    out
}

pub fn collect_cargo_bins(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(manifest) = find_ancestor_file(cwd, &["Cargo.toml"]) else {
        return Vec::new();
    };
    let Some(text) = read_bounded_utf8(&manifest, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    let parsed = parse_cargo_toml_lightweight(&text);
    let crate_dir = manifest.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for bin in parsed.bins {
        if seen.insert(bin.clone()) {
            out.push(make_cargo_target(bin, "bin", "Cargo binary target"));
        }
    }
    if crate_dir.join("src").join("main.rs").is_file()
        && let Some(pkg) = parsed.package_name
        && seen.insert(pkg.clone())
    {
        out.push(make_cargo_target(
            pkg,
            "bin",
            "Default Cargo binary (src/main.rs)",
        ));
    }
    collect_rs_targets_in_dir(
        &crate_dir.join("src").join("bin"),
        "bin",
        &mut seen,
        &mut out,
    );
    out
}

pub fn collect_cargo_examples(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(manifest) = find_ancestor_file(cwd, &["Cargo.toml"]) else {
        return Vec::new();
    };
    let Some(text) = read_bounded_utf8(&manifest, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    let parsed = parse_cargo_toml_lightweight(&text);
    let crate_dir = manifest.parent().unwrap_or_else(|| Path::new("."));
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for ex in parsed.examples {
        if seen.insert(ex.clone()) {
            out.push(make_cargo_target(ex, "example", "Cargo example target"));
        }
    }
    collect_rs_targets_in_dir(&crate_dir.join("examples"), "example", &mut seen, &mut out);
    out
}

pub fn collect_cargo_features(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(manifest) = find_ancestor_file(cwd, &["Cargo.toml"]) else {
        return Vec::new();
    };
    let Some(text) = read_bounded_utf8(&manifest, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    let parsed = parse_cargo_toml_lightweight(&text);
    let mut seen = HashSet::new();
    parsed
        .features
        .into_iter()
        .filter(|(k, _)| seen.insert(k.clone()))
        .map(|(feat, deps)| {
            let is_default = feat == "default";
            DynamicCandidate {
                label: feat.clone(),
                insert_text: feat,
                kind: CompletionKind::Target,
                detail: Some("feature".to_string()),
                description: if deps.is_empty() {
                    "Cargo feature".to_string()
                } else {
                    format!("Feature = {deps}")
                },
                source_tag: "Cargo.toml",
                append_space: true,
                is_primary: is_default,
            }
        })
        .collect()
}

fn collect_rs_targets_in_dir(
    dir: &Path,
    kind_label: &'static str,
    seen: &mut HashSet<String>,
    out: &mut Vec<DynamicCandidate>,
) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut names = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_file()
            && p.extension().is_some_and(|e| e == "rs")
            && let Some(stem) = p.file_stem().and_then(|s| s.to_str())
        {
            names.push(stem.to_string());
        } else if p.is_dir()
            && p.join("main.rs").is_file()
            && let Some(dir_name) = p.file_name().and_then(|s| s.to_str())
        {
            names.push(dir_name.to_string());
        }
    }
    names.sort();
    for name in names {
        if seen.insert(name.clone()) {
            let desc = if kind_label == "bin" {
                "Cargo binary (src/bin)"
            } else {
                "Cargo example (examples/)"
            };
            out.push(make_cargo_target(name, kind_label, desc));
        }
    }
}

fn make_cargo_target(name: String, detail: &str, description: &str) -> DynamicCandidate {
    DynamicCandidate {
        label: name.clone(),
        insert_text: name,
        kind: CompletionKind::Target,
        detail: Some(detail.to_string()),
        description: description.to_string(),
        source_tag: "Cargo.toml",
        append_space: true,
        is_primary: false,
    }
}

// --- npm scripts (`package.json`, zero-dependency RFC-8259 parser) ---

pub fn collect_npm_scripts(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(pkg_path) = find_ancestor_file(cwd, &["package.json"]) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&pkg_path, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_npm_scripts_json(&content)
}

/// Parses strictly the top-level `"scripts"` object from `package.json`.
pub fn parse_npm_scripts_json(content: &str) -> Vec<DynamicCandidate> {
    let scripts = extract_top_level_json_string_map(content, "scripts");
    scripts
        .into_iter()
        .map(|(name, cmd)| {
            let is_common = matches!(
                name.as_str(),
                "dev" | "start" | "build" | "test" | "lint" | "check"
            );
            DynamicCandidate {
                label: name.clone(),
                insert_text: name,
                kind: CompletionKind::Target,
                detail: Some("script".to_string()),
                description: truncate_preview(&cmd, 80),
                source_tag: "package.json",
                append_space: true,
                is_primary: is_common,
            }
        })
        .collect()
}

struct JsonCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonCursor<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn eat(&mut self, expected: u8) -> bool {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_string(&mut self) -> Option<String> {
        if !self.eat(b'"') {
            return None;
        }
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            match b {
                b'"' => return Some(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos)?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            if self.pos + 4 <= self.bytes.len() {
                                let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                                    .ok()?;
                                self.pos += 4;
                                if let Ok(code) = u32::from_str_radix(hex, 16)
                                    && let Some(ch) = char::from_u32(code)
                                {
                                    out.push(ch);
                                }
                            }
                        }
                        other => out.push(other as char),
                    }
                }
                _ => {
                    // Decode full UTF-8 sequence starting at `self.pos - 1`.
                    let start = self.pos - 1;
                    let rest = std::str::from_utf8(&self.bytes[start..]).ok()?;
                    let ch = rest.chars().next()?;
                    self.pos = start + ch.len_utf8();
                    out.push(ch);
                }
            }
        }
        None
    }

    fn skip_value(&mut self, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        let Some(b) = self.peek() else {
            return false;
        };
        match b {
            b'"' => self.parse_string().is_some(),
            b'{' => {
                self.pos += 1;
                if self.eat(b'}') {
                    return true;
                }
                loop {
                    if self.parse_string().is_none() || !self.eat(b':') {
                        return false;
                    }
                    if !self.skip_value(depth + 1) {
                        return false;
                    }
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b'}');
                }
            }
            b'[' => {
                self.pos += 1;
                if self.eat(b']') {
                    return true;
                }
                loop {
                    if !self.skip_value(depth + 1) {
                        return false;
                    }
                    if self.eat(b',') {
                        continue;
                    }
                    return self.eat(b']');
                }
            }
            b't' => self.eat_literal(b"true"),
            b'f' => self.eat_literal(b"false"),
            b'n' => self.eat_literal(b"null"),
            b'-' | b'0'..=b'9' => {
                while self.pos < self.bytes.len()
                    && matches!(
                        self.bytes[self.pos],
                        b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'
                    )
                {
                    self.pos += 1;
                }
                true
            }
            _ => false,
        }
    }

    fn eat_literal(&mut self, lit: &[u8]) -> bool {
        self.skip_ws();
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            true
        } else {
            false
        }
    }
}

fn extract_top_level_json_string_map(content: &str, target_key: &str) -> Vec<(String, String)> {
    let mut cur = JsonCursor::new(content);
    if !cur.eat(b'{') {
        return Vec::new();
    }
    if cur.eat(b'}') {
        return Vec::new();
    }
    while let Some(key) = cur.parse_string() {
        if !cur.eat(b':') {
            break;
        }
        if key == target_key {
            let mut out = Vec::new();
            if !cur.eat(b'{') {
                break;
            }
            if cur.eat(b'}') {
                return out;
            }
            while let Some(k) = cur.parse_string() {
                if !cur.eat(b':') {
                    break;
                }
                if cur.peek() == Some(b'"') {
                    if let Some(v) = cur.parse_string() {
                        out.push((k, v));
                    } else {
                        break;
                    }
                } else if !cur.skip_value(1) {
                    break;
                }
                if cur.eat(b',') {
                    continue;
                }
                let _ = cur.eat(b'}');
                break;
            }
            return out;
        } else if !cur.skip_value(1) {
            break;
        }
        if !cur.eat(b',') {
            break;
        }
    }
    Vec::new()
}

// --- Make targets ---

pub fn collect_make_targets(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(mk) = find_ancestor_file(cwd, &["GNUmakefile", "Makefile", "makefile"]) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&mk, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_makefile_targets(&content)
}

pub fn parse_makefile_targets(content: &str) -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending_doc: Option<String> = None;
    let mut in_define = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            pending_doc = None;
            continue;
        }
        if trimmed.starts_with('#') {
            let doc = trimmed.trim_start_matches('#').trim();
            if !doc.is_empty() {
                pending_doc = Some(doc.to_string());
            }
            continue;
        }
        if raw_line.starts_with('\t') || raw_line.starts_with(' ') {
            pending_doc = None;
            continue;
        }
        if trimmed.starts_with("define ") {
            in_define = true;
            pending_doc = None;
            continue;
        }
        if trimmed == "endef" {
            in_define = false;
            pending_doc = None;
            continue;
        }
        if in_define {
            continue;
        }
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if matches!(
            first_word,
            "ifeq"
                | "ifneq"
                | "ifdef"
                | "ifndef"
                | "else"
                | "endif"
                | "include"
                | "-include"
                | "sinclude"
                | "export"
                | "unexport"
                | "override"
                | "vpath"
        ) {
            pending_doc = None;
            continue;
        }

        let Some(colon_idx) = trimmed.find(':') else {
            pending_doc = None;
            continue;
        };
        let lhs = trimmed[..colon_idx].trim();
        let rhs = &trimmed[colon_idx + 1..];
        // Skip variable assignments (`FOO := bar`, `FOO ::= bar`, `FOO = a:b`).
        if lhs.is_empty() || lhs.contains('=') || rhs.starts_with('=') || rhs.starts_with(":=") {
            pending_doc = None;
            continue;
        }

        let inline_doc = rhs
            .split_once("##")
            .map(|(_, d)| d.trim().to_string())
            .filter(|d| !d.is_empty());
        let doc = inline_doc
            .or_else(|| pending_doc.take())
            .unwrap_or_else(|| "Makefile target".to_string());

        for target in lhs.split_whitespace() {
            if target.starts_with('.')
                || target.contains(['%', '$', '(', ')', '*', '?'])
                || !seen.insert(target.to_string())
            {
                continue;
            }
            out.push(DynamicCandidate {
                label: target.to_string(),
                insert_text: target.to_string(),
                kind: CompletionKind::Target,
                detail: Some("make".to_string()),
                description: truncate_preview(&doc, 80),
                source_tag: "Makefile",
                append_space: true,
                is_primary: matches!(target, "all" | "build" | "test" | "run" | "clean"),
            });
        }
        pending_doc = None;
    }

    out
}

// --- Just recipes ---

pub fn collect_just_recipes(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(jf) = find_ancestor_file(cwd, &["justfile", "Justfile", ".justfile"]) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&jf, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_justfile_recipes(&content)
}

pub fn parse_justfile_recipes(content: &str) -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut doc_lines: Vec<String> = Vec::new();
    let mut is_private = false;

    for raw_line in content.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            doc_lines.clear();
            is_private = false;
            continue;
        }
        // Indented recipe body line.
        if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
            doc_lines.clear();
            is_private = false;
            continue;
        }
        if let Some(comment) = trimmed.strip_prefix('#') {
            let clean = comment.trim();
            if !clean.is_empty() && !clean.starts_with('!') {
                doc_lines.push(clean.to_string());
            }
            continue;
        }
        // Recipe attributes like `[private]` or `[doc("Build release")]`.
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let attr = trimmed[1..trimmed.len() - 1].trim();
            if attr == "private" {
                is_private = true;
            } else if let Some(rest) = attr.strip_prefix("doc(")
                && let Some(d) = extract_first_quoted(rest)
            {
                doc_lines.clear();
                doc_lines.push(d);
            }
            continue;
        }

        // `alias b := build`
        if let Some(rest) = trimmed.strip_prefix("alias ") {
            if let Some((lhs, rhs)) = rest.split_once(":=") {
                let alias_name = lhs.trim();
                let target = rhs.trim();
                if is_valid_just_ident(alias_name)
                    && !alias_name.starts_with('_')
                    && seen.insert(alias_name.to_string())
                {
                    out.push(DynamicCandidate {
                        label: alias_name.to_string(),
                        insert_text: alias_name.to_string(),
                        kind: CompletionKind::Target,
                        detail: Some("alias".to_string()),
                        description: format!("Alias for `{target}`"),
                        source_tag: "justfile",
                        append_space: true,
                        is_primary: false,
                    });
                }
            }
            doc_lines.clear();
            is_private = false;
            continue;
        }

        // Skip keywords & variable assignments (`foo := bar`).
        let first_word = trimmed.split_whitespace().next().unwrap_or("");
        if matches!(first_word, "set" | "export" | "import" | "mod" | "unexport") {
            doc_lines.clear();
            is_private = false;
            continue;
        }

        let Some(colon_idx) = trimmed.find(':') else {
            doc_lines.clear();
            is_private = false;
            continue;
        };
        if trimmed[colon_idx..].starts_with(":=") {
            doc_lines.clear();
            is_private = false;
            continue;
        }

        let header = trimmed[..colon_idx].trim();
        let recipe_head = header.strip_prefix('@').unwrap_or(header);
        let recipe_name = recipe_head.split_whitespace().next().unwrap_or("");

        if !is_private
            && !recipe_name.starts_with('_')
            && is_valid_just_ident(recipe_name)
            && seen.insert(recipe_name.to_string())
        {
            let description = if doc_lines.is_empty() {
                "Just recipe".to_string()
            } else {
                truncate_preview(&doc_lines.join(" "), 80)
            };
            out.push(DynamicCandidate {
                label: recipe_name.to_string(),
                insert_text: recipe_name.to_string(),
                kind: CompletionKind::Target,
                detail: Some("just".to_string()),
                description,
                source_tag: "justfile",
                append_space: true,
                is_primary: out.is_empty(),
            });
        }
        doc_lines.clear();
        is_private = false;
    }

    out
}

fn is_valid_just_ident(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

// --- Docker Compose services ---

pub fn collect_docker_compose_services(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(compose) = find_ancestor_file(
        cwd,
        &[
            "compose.yaml",
            "compose.yml",
            "docker-compose.yaml",
            "docker-compose.yml",
        ],
    ) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&compose, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_docker_compose_services(&content)
}

pub fn parse_docker_compose_services(content: &str) -> Vec<DynamicCandidate> {
    let mut in_services = false;
    let mut service_indent: Option<usize> = None;
    let mut services: Vec<(String, Option<String>)> = Vec::new();
    let mut current_idx: Option<usize> = None;

    for raw_line in content.lines() {
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "..." {
            continue;
        }
        let indent = raw_line.bytes().take_while(|&b| b == b' ').count();

        if indent == 0 {
            if trimmed == "services:" {
                in_services = true;
                service_indent = None;
                current_idx = None;
            } else {
                in_services = false;
                current_idx = None;
            }
            continue;
        }

        if !in_services {
            continue;
        }

        let expected_indent = *service_indent.get_or_insert(indent);
        if indent == expected_indent {
            current_idx = None;
            if let Some((raw_key, _)) = trimmed.split_once(':') {
                let name = raw_key.trim().trim_matches(['"', '\'']);
                if !name.is_empty() && !name.starts_with("x-") && !name.starts_with('-') {
                    if let Some(pos) = services.iter().position(|(s, _)| s == name) {
                        current_idx = Some(pos);
                    } else {
                        services.push((name.to_string(), None));
                        current_idx = Some(services.len() - 1);
                    }
                }
            }
        } else if indent > expected_indent
            && let Some(idx) = current_idx
            && services[idx].1.is_none()
            && let Some((k, v)) = trimmed.split_once(':')
            && matches!(k.trim(), "image" | "container_name")
        {
            let val = v.trim().trim_matches(['"', '\'']);
            if !val.is_empty() {
                services[idx].1 = Some(val.to_string());
            }
        }
    }

    services
        .into_iter()
        .map(|(name, image)| DynamicCandidate {
            label: name.clone(),
            insert_text: name,
            kind: CompletionKind::Target,
            detail: Some("service".to_string()),
            description: image.unwrap_or_else(|| "Docker Compose service".to_string()),
            source_tag: "compose",
            append_space: true,
            is_primary: false,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 4. Cloud & System Providers (Kubernetes, Systemd, Signals, EnvVars, Commands)
// ---------------------------------------------------------------------------

fn resolve_kubeconfig_paths() -> Vec<PathBuf> {
    if let Ok(env_val) = std::env::var("KUBECONFIG") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let paths: Vec<PathBuf> = env_val
            .split(sep)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }
    dirs::home_dir().map_or_default(|h| vec![h.join(".kube").join("config")])
}

fn collect_default_kube_contexts() -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for path in resolve_kubeconfig_paths() {
        if let Some(text) = read_bounded_utf8(&path, MAX_READ_FILE_BYTES) {
            for cand in parse_kubeconfig_contexts(&text) {
                if seen.insert(cand.label.clone()) {
                    out.push(cand);
                }
            }
        }
    }
    out
}

fn collect_default_kube_namespaces() -> Vec<DynamicCandidate> {
    let mut combined = String::new();
    for path in resolve_kubeconfig_paths() {
        if let Some(text) = read_bounded_utf8(&path, MAX_READ_FILE_BYTES) {
            combined.push_str(&text);
            combined.push('\n');
        }
    }
    parse_kubeconfig_namespaces(&combined)
}

#[derive(Default)]
struct KubeContextRecord {
    name: Option<String>,
    cluster: Option<String>,
    namespace: Option<String>,
}

fn parse_kubeconfig_records(content: &str) -> (Option<String>, Vec<KubeContextRecord>) {
    let mut current_context: Option<String> = None;
    let mut in_contexts = false;
    let mut records: Vec<KubeContextRecord> = Vec::new();
    let mut cur_record: Option<KubeContextRecord> = None;

    for raw_line in content.lines() {
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = raw_line.bytes().take_while(|&b| b == b' ').count();

        let is_dash_item = trimmed
            .strip_prefix('-')
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));

        if indent == 0 && !(in_contexts && is_dash_item) {
            if let Some(rec) = cur_record.take() {
                records.push(rec);
            }
            if let Some(val) = trimmed.strip_prefix("current-context:") {
                let v = val.trim().trim_matches(['"', '\'']);
                if !v.is_empty() {
                    current_context = Some(v.to_string());
                }
                in_contexts = false;
            } else {
                in_contexts = trimmed == "contexts:";
            }
            continue;
        }

        if !in_contexts {
            continue;
        }

        if is_dash_item && let Some(after_dash) = trimmed.strip_prefix('-') {
            if let Some(rec) = cur_record.take() {
                records.push(rec);
            }
            let mut rec = KubeContextRecord::default();
            let rest = after_dash.trim();
            if let Some((k, v)) = rest.split_once(':') {
                apply_kube_context_kv(&mut rec, k.trim(), v.trim().trim_matches(['"', '\'']));
            }
            cur_record = Some(rec);
            continue;
        }

        if let Some(ref mut rec) = cur_record
            && let Some((k, v)) = trimmed.split_once(':')
        {
            apply_kube_context_kv(rec, k.trim(), v.trim().trim_matches(['"', '\'']));
        }
    }

    if let Some(rec) = cur_record {
        records.push(rec);
    }

    (current_context, records)
}

fn apply_kube_context_kv(rec: &mut KubeContextRecord, key: &str, val: &str) {
    if val.is_empty() {
        return;
    }
    match key {
        "name" => rec.name = Some(val.to_string()),
        "cluster" => rec.cluster = Some(val.to_string()),
        "namespace" => rec.namespace = Some(val.to_string()),
        _ => {}
    }
}

/// Parses Kubernetes contexts from kubeconfig YAML text, placing `current-context` first.
pub fn parse_kubeconfig_contexts(content: &str) -> Vec<DynamicCandidate> {
    let (current_context, records) = parse_kubeconfig_records(content);
    let mut items: Vec<DynamicCandidate> = records
        .into_iter()
        .filter_map(|rec| {
            let name = rec.name?;
            let is_current = current_context.as_deref() == Some(name.as_str());
            let mut desc_parts = Vec::new();
            if let Some(cluster) = rec.cluster {
                desc_parts.push(format!("cluster: {cluster}"));
            }
            if let Some(ns) = rec.namespace {
                desc_parts.push(format!("ns: {ns}"));
            }
            let description = if desc_parts.is_empty() {
                "Kubernetes context".to_string()
            } else {
                desc_parts.join(" • ")
            };
            Some(DynamicCandidate {
                label: name.clone(),
                insert_text: name,
                kind: CompletionKind::Host,
                detail: Some(if is_current { "current" } else { "context" }.to_string()),
                description,
                source_tag: "kube",
                append_space: true,
                is_primary: is_current,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.label.cmp(&b.label))
    });
    items
}

/// Parses Kubernetes namespaces from kubeconfig contexts + standard system namespaces.
pub fn parse_kubeconfig_namespaces(content: &str) -> Vec<DynamicCandidate> {
    let (current_context, records) = parse_kubeconfig_records(content);
    let active_ns = records
        .iter()
        .find(|r| r.name.as_deref() == current_context.as_deref())
        .and_then(|r| r.namespace.clone());

    let mut seen = HashSet::new();
    let mut out = Vec::new();

    if let Some(ref ns) = active_ns
        && seen.insert(ns.clone())
    {
        out.push(DynamicCandidate {
            label: ns.clone(),
            insert_text: ns.clone(),
            kind: CompletionKind::ArgValue,
            detail: Some("current".to_string()),
            description: "Active context namespace".to_string(),
            source_tag: "kube",
            append_space: true,
            is_primary: true,
        });
    }

    for rec in records {
        if let Some(ns) = rec.namespace
            && seen.insert(ns.clone())
        {
            out.push(DynamicCandidate {
                label: ns.clone(),
                insert_text: ns,
                kind: CompletionKind::ArgValue,
                detail: Some("namespace".to_string()),
                description: "Configured Kubernetes namespace".to_string(),
                source_tag: "kube",
                append_space: true,
                is_primary: false,
            });
        }
    }

    for builtin in ["default", "kube-system", "kube-public", "kube-node-lease"] {
        if seen.insert(builtin.to_string()) {
            out.push(DynamicCandidate {
                label: builtin.to_string(),
                insert_text: builtin.to_string(),
                kind: CompletionKind::ArgValue,
                detail: Some("namespace".to_string()),
                description: "Standard Kubernetes namespace".to_string(),
                source_tag: "kube",
                append_space: true,
                is_primary: builtin == "default",
            });
        }
    }
    out
}

// --- Systemd units (Linux only at runtime; helper testable cross-platform) ---

fn collect_default_systemd_units() -> Vec<DynamicCandidate> {
    #[cfg(target_os = "linux")]
    {
        let mut owned_dirs: Vec<PathBuf> = vec![
            PathBuf::from("/etc/systemd/system"),
            PathBuf::from("/run/systemd/system"),
            PathBuf::from("/usr/lib/systemd/system"),
            PathBuf::from("/lib/systemd/system"),
        ];
        if let Some(home) = dirs::home_dir() {
            owned_dirs.push(home.join(".config").join("systemd").join("user"));
        }
        let refs: Vec<&Path> = owned_dirs.iter().map(PathBuf::as_path).collect();
        scan_systemd_unit_dirs(&refs)
    }
    #[cfg(not(target_os = "linux"))]
    {
        Vec::new()
    }
}

/// Scans systemd unit directories for `.service`, `.timer`, and `.socket` units.
pub fn scan_systemd_unit_dirs(dirs: &[&Path]) -> Vec<DynamicCandidate> {
    let mut seen = HashSet::new();
    let mut units: Vec<(String, &'static str)> = Vec::new();

    for dir in dirs {
        if units.len() >= MAX_SYSTEMD_UNITS {
            break;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            continue;
        };
        for entry in rd.flatten() {
            if units.len() >= MAX_SYSTEMD_UNITS {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let ext = Path::new(&name).extension().and_then(|e| e.to_str());
            let unit_type = if ext.is_some_and(|e| e.eq_ignore_ascii_case("service")) {
                "service"
            } else if ext.is_some_and(|e| e.eq_ignore_ascii_case("timer")) {
                "timer"
            } else if ext.is_some_and(|e| e.eq_ignore_ascii_case("socket")) {
                "socket"
            } else {
                continue;
            };
            if entry.file_type().is_ok_and(|ft| ft.is_dir()) {
                continue;
            }
            if seen.insert(name.clone()) {
                units.push((name, unit_type));
            }
        }
    }

    units.sort_by(|a, b| a.0.cmp(&b.0));
    units
        .into_iter()
        .map(|(name, unit_type)| DynamicCandidate {
            label: name.clone(),
            insert_text: name,
            kind: CompletionKind::Target,
            detail: Some(unit_type.to_string()),
            description: format!("systemd {unit_type} unit"),
            source_tag: "systemd",
            append_space: true,
            is_primary: unit_type == "service",
        })
        .collect()
}

// --- Static POSIX Signals ---

const POSIX_SIGNALS: &[(&str, u8, &str, bool)] = &[
    ("TERM", 15, "Graceful termination request (default)", true),
    ("KILL", 9, "Forceful immediate kill (uncatchable)", true),
    ("HUP", 1, "Hangup / reload daemon configuration", true),
    ("INT", 2, "Interrupt from keyboard (Ctrl+C)", true),
    ("QUIT", 3, "Quit process with core dump", false),
    ("USR1", 10, "User-defined signal 1", false),
    ("USR2", 12, "User-defined signal 2", false),
    ("STOP", 19, "Pause / suspend process execution", false),
    ("CONT", 18, "Resume a stopped process", false),
    ("ALRM", 14, "Alarm clock timer expiration", false),
    ("PIPE", 13, "Broken pipe write notification", false),
];

/// Returns static POSIX signal completion candidates with signal numbers & descriptions.
pub fn static_posix_signals() -> Vec<DynamicCandidate> {
    POSIX_SIGNALS
        .iter()
        .map(|&(name, num, desc, is_primary)| DynamicCandidate {
            label: name.to_string(),
            insert_text: name.to_string(),
            kind: CompletionKind::ArgValue,
            detail: Some(format!("sig {num}")),
            description: desc.to_string(),
            source_tag: "signal",
            append_space: true,
            is_primary,
        })
        .collect()
}

// --- Environment Variables & Shell Commands (from SessionEnvSnapshot) ---

fn default_env_style(shell: ShellDialect) -> EnvVarStyle {
    match shell {
        ShellDialect::Posix | ShellDialect::Fish => EnvVarStyle::Dollar,
        ShellDialect::PowerShell => EnvVarStyle::PowerShellEnv,
        ShellDialect::Cmd => EnvVarStyle::CmdPercent,
    }
}

/// Formats environment variables from `env.env_vars` according to the active [`EnvVarStyle`].
pub fn complete_env_vars(env: &SessionEnvSnapshot, style: EnvVarStyle) -> Vec<DynamicCandidate> {
    env.env_vars
        .iter()
        .map(|entry| {
            let formatted = match style {
                EnvVarStyle::Dollar => format!("${}", entry.name),
                EnvVarStyle::DollarBrace => format!("${{{}}}", entry.name),
                EnvVarStyle::PowerShellEnv => format!("$env:{}", entry.name),
                EnvVarStyle::CmdPercent => format!("%{}%", entry.name),
            };
            let description = entry
                .preview
                .as_deref()
                .map_or_else(|| "Environment variable".to_string(), ToString::to_string);
            DynamicCandidate {
                label: formatted.clone(),
                insert_text: formatted,
                kind: CompletionKind::EnvVar,
                detail: entry.preview.is_none().then(|| "redacted".to_string()),
                description,
                source_tag: "env",
                append_space: false,
                is_primary: matches!(
                    entry.name.as_ref(),
                    "HOME" | "PATH" | "USER" | "PWD" | "SHELL" | "EDITOR" | "USERPROFILE"
                ),
            }
        })
        .collect()
}

fn complete_shell_commands(env: &SessionEnvSnapshot) -> Vec<DynamicCandidate> {
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(env.builtins.len() + env.executables.len());

    for &builtin in env.builtins {
        if seen.insert(builtin.to_string()) {
            out.push(DynamicCandidate {
                label: builtin.to_string(),
                insert_text: builtin.to_string(),
                kind: CompletionKind::Builtin,
                detail: Some(env.shell.as_str().to_string()),
                description: "Shell builtin".to_string(),
                source_tag: "shell",
                append_space: true,
                is_primary: true,
            });
        }
    }

    for exe in env.executables.iter() {
        let name = exe.name.as_ref();
        if seen.insert(name.to_string()) {
            out.push(DynamicCandidate {
                label: name.to_string(),
                insert_text: name.to_string(),
                kind: CompletionKind::Command,
                detail: None,
                description: exe
                    .full_path
                    .as_deref()
                    .map_or_else(|| "Installed command".to_string(), ToString::to_string),
                source_tag: "PATH",
                append_space: true,
                is_primary: false,
            });
        }
    }

    out
}

// ---------------------------------------------------------------------------
// 5. Side-Effect-Free Unknown-Command Flag Discovery (Read-Only Fish Parser)
// ---------------------------------------------------------------------------

fn is_safe_command_filename(cmd: &str) -> bool {
    !cmd.is_empty()
        && cmd.len() <= 128
        && cmd != "."
        && cmd != ".."
        && !cmd.contains(['/', '\\', '\0'])
        && cmd
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

/// Reads installed Fish completion scripts for `cmd` (read-only, NEVER executes any subprocess)
/// and extracts flag hints.
pub fn lookup_external_flags(cmd: &str) -> Vec<DynamicFlagHint> {
    if !is_safe_command_filename(cmd) {
        return Vec::new();
    }
    let file_name = format!("{cmd}.fish");
    let mut search_paths: Vec<PathBuf> = Vec::with_capacity(4);
    if let Some(home) = dirs::home_dir() {
        search_paths.push(
            home.join(".config")
                .join("fish")
                .join("completions")
                .join(&file_name),
        );
    }
    search_paths.push(Path::new("/opt/homebrew/share/fish/completions").join(&file_name));
    search_paths.push(Path::new("/usr/local/share/fish/completions").join(&file_name));
    search_paths.push(Path::new("/usr/share/fish/completions").join(&file_name));

    for path in search_paths {
        if let Some(content) = read_bounded_utf8(&path, MAX_READ_FILE_BYTES) {
            let hints = parse_fish_completions(cmd, &content);
            if !hints.is_empty() {
                return hints;
            }
        }
    }
    Vec::new()
}

/// Parses Fish shell `complete -c <cmd> ...` statements into [`DynamicFlagHint`] records.
pub fn parse_fish_completions(cmd: &str, content: &str) -> Vec<DynamicFlagHint> {
    let mut out = Vec::new();
    let mut seen: HashSet<(Option<String>, Option<String>)> = HashSet::new();

    // Join backslash line continuations cleanly.
    let mut logical_lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for raw in content.lines() {
        let trimmed_end = raw.trim_end();
        if let Some(without_bs) = trimmed_end.strip_suffix('\\') {
            current.push_str(without_bs);
            current.push(' ');
        } else {
            current.push_str(trimmed_end);
            if current.trim().is_empty() {
                current.clear();
            } else {
                logical_lines.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.trim().is_empty() {
        logical_lines.push(current);
    }

    for line in logical_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let tokens = tokenize_fish_line(trimmed);
        if tokens.first().map(String::as_str) != Some("complete") {
            continue;
        }

        let mut target_cmd: Option<String> = None;
        let mut short: Option<String> = None;
        let mut long: Option<String> = None;
        let mut description = String::new();
        let mut takes_value = false;

        let mut i = 1usize;
        while i < tokens.len() {
            let tok = tokens[i].as_str();
            match tok {
                "-c" | "--command" => {
                    if let Some(v) = tokens.get(i + 1) {
                        target_cmd = Some(v.clone());
                        i += 2;
                        continue;
                    }
                }
                "-s" | "--short-option" => {
                    if let Some(v) = tokens.get(i + 1)
                        && !v.is_empty()
                    {
                        short = Some(format!("-{}", v.trim_start_matches('-')));
                        i += 2;
                        continue;
                    }
                }
                "-l" | "--long-option" => {
                    if let Some(v) = tokens.get(i + 1)
                        && !v.is_empty()
                    {
                        long = Some(format!("--{}", v.trim_start_matches('-')));
                        i += 2;
                        continue;
                    }
                }
                "-o" | "--old-option" => {
                    if let Some(v) = tokens.get(i + 1)
                        && !v.is_empty()
                    {
                        long = Some(format!("-{}", v.trim_start_matches('-')));
                        i += 2;
                        continue;
                    }
                }
                "-d" | "--description" => {
                    if let Some(v) = tokens.get(i + 1) {
                        description.clone_from(v);
                        i += 2;
                        continue;
                    }
                }
                "-r" | "--require-parameter" | "-x" | "--exclusive" | "-F" | "--force-files" => {
                    takes_value = true;
                }
                "-a" | "--arguments" | "-n" | "--condition" | "-w" | "--wraps" => {
                    // Skip the option's argument token so we don't misparse flags inside it.
                    i += 2;
                    continue;
                }
                _ => {
                    if let Some(v) = tok.strip_prefix("--command=") {
                        target_cmd = Some(v.to_string());
                    } else if let Some(v) = tok.strip_prefix("--short-option=") {
                        if !v.is_empty() {
                            short = Some(format!("-{}", v.trim_start_matches('-')));
                        }
                    } else if let Some(v) = tok.strip_prefix("--long-option=") {
                        if !v.is_empty() {
                            long = Some(format!("--{}", v.trim_start_matches('-')));
                        }
                    } else if let Some(v) = tok.strip_prefix("--old-option=") {
                        if !v.is_empty() {
                            long = Some(format!("-{}", v.trim_start_matches('-')));
                        }
                    } else if let Some(v) = tok.strip_prefix("--description=") {
                        description = v.to_string();
                    } else if tok.starts_with('-')
                        && !tok.starts_with("--")
                        && tok.len() >= 2
                        && (tok.contains('r') || tok.contains('x'))
                        && !tok.contains(['c', 's', 'l', 'o', 'd', 'a', 'n'])
                    {
                        takes_value = true;
                    }
                }
            }
            i += 1;
        }

        if target_cmd.as_deref() != Some(cmd) {
            continue;
        }
        if short.is_none() && long.is_none() {
            continue;
        }
        let dedup_key = (short.clone(), long.clone());
        if seen.insert(dedup_key) {
            out.push(DynamicFlagHint {
                short,
                long,
                takes_value,
                description,
            });
        }
    }

    out
}

fn tokenize_fish_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = line.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_single {
            if ch == '\\' {
                if let Some(&next) = chars.peek()
                    && matches!(next, '\'' | '\\')
                {
                    cur.push(next);
                    chars.next();
                } else {
                    cur.push(ch);
                }
            } else if ch == '\'' {
                in_single = false;
            } else {
                cur.push(ch);
            }
        } else if in_double {
            if ch == '\\' {
                if let Some(&next) = chars.peek()
                    && matches!(next, '"' | '\\' | '$')
                {
                    cur.push(next);
                    chars.next();
                } else {
                    cur.push(ch);
                }
            } else if ch == '"' {
                in_double = false;
            } else {
                cur.push(ch);
            }
        } else {
            match ch {
                '#' if cur.is_empty() => break,
                ';' => break,
                '\'' => in_single = true,
                '"' => in_double = true,
                '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    }
                }
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            }
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

// ---------------------------------------------------------------------------
// Shared Lightweight String Utilities
// ---------------------------------------------------------------------------

fn strip_hash_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn strip_yaml_comment(line: &str) -> &str {
    let mut in_single = false;
    let mut in_double = false;
    let mut prev_ws = true;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '#' if !in_single && !in_double && prev_ws => return &line[..idx],
            _ => {}
        }
        prev_ws = ch.is_whitespace();
    }
    line
}

fn extract_first_quoted(s: &str) -> Option<String> {
    extract_quoted_strings(s).into_iter().next()
}

fn extract_quoted_strings(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' || ch == '\'' {
            let quote = ch;
            let mut buf = String::new();
            while let Some(c) = chars.next() {
                if c == '\\' && quote == '"' {
                    if let Some(escaped) = chars.next() {
                        buf.push(escaped);
                    }
                } else if c == quote {
                    out.push(buf);
                    break;
                } else {
                    buf.push(c);
                }
            }
        }
    }
    out
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::EnvVarEntry;
    use std::sync::atomic::AtomicUsize;

    static DYN_TEST_SEQ: AtomicUsize = AtomicUsize::new(0);

    struct TempDirGuard {
        path: PathBuf,
    }

    impl TempDirGuard {
        fn new(tag: &str) -> Self {
            let seq = DYN_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path =
                std::env::temp_dir().join(format!("pawsh_dyn_test_{tag}_{pid}_{seq}_{nanos}"));
            fs::create_dir_all(&path).expect("create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn str_path(&self) -> &str {
            self.path.to_str().expect("temp dir UTF-8")
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn git_providers_read_regular_repo_packed_refs_remotes_stashes_and_worktree() {
        let root = TempDirGuard::new("git_repo");
        let dot_git = root.path().join(".git");
        fs::create_dir_all(dot_git.join("refs/heads/feature")).expect("mkdir heads");
        fs::create_dir_all(dot_git.join("refs/tags")).expect("mkdir tags");
        fs::create_dir_all(dot_git.join("logs/refs")).expect("mkdir logs");
        fs::create_dir_all(root.path().join("src/nested")).expect("mkdir nested cwd");

        fs::write(dot_git.join("HEAD"), "ref: refs/heads/feature/auth\n").expect("write HEAD");
        fs::write(dot_git.join("refs/heads/main"), "1111\n").expect("write main");
        fs::write(dot_git.join("refs/heads/feature/auth"), "2222\n").expect("write feature/auth");
        fs::write(dot_git.join("refs/tags/v1.2.0"), "3333\n").expect("write tag");
        fs::write(
            dot_git.join("packed-refs"),
            "# pack-refs with: peeled fully-peeled sorted\n\
             4444 refs/heads/release/2.0\n\
             5555 refs/tags/v1.0.0\n\
             ^6666\n",
        )
        .expect("write packed-refs");
        fs::write(
            dot_git.join("config"),
            "[core]\n\trepositoryformatversion = 0\n\
             [remote \"origin\"]\n\turl = git@github.com:pawsh/pawsh.git\n\
             [remote \"upstream\"]\n\turl = https://github.com/upstream/pawsh.git\n",
        )
        .expect("write config");
        fs::write(
            dot_git.join("logs/refs/stash"),
            "0000 1111 Dev <d@e.io> 1700000000 +0000\tWIP on main: older stash\n\
             1111 2222 Dev <d@e.io> 1700000100 +0000\tOn feature/auth: newest stash\n",
        )
        .expect("write stash log");

        let nested_cwd = root.path().join("src/nested");
        let env = SessionEnvSnapshot::local_default();
        let mut reg = DynamicProviderRegistry::new();

        // Branches: HEAD branch first with `HEAD` detail, includes packed-refs.
        let branches = reg.query(
            DynamicProviderKind::GitBranches,
            nested_cwd.to_str(),
            &env,
            true,
            None,
        );
        assert!(!branches.loading);
        assert_eq!(branches.candidates[0].label, "feature/auth");
        assert_eq!(branches.candidates[0].detail.as_deref(), Some("HEAD"));
        assert!(branches.candidates[0].is_primary);
        assert!(branches.candidates.iter().any(|c| c.label == "main"));
        assert!(branches.candidates.iter().any(|c| c.label == "release/2.0"));

        // Tags: loose + packed.
        let tags = collect_git_tags(&nested_cwd);
        assert!(tags.iter().any(|c| c.label == "v1.2.0"));
        assert!(tags.iter().any(|c| c.label == "v1.0.0"));

        // Remotes with URL description.
        let remotes = collect_git_remotes(&nested_cwd);
        let origin = remotes
            .iter()
            .find(|r| r.label == "origin")
            .expect("origin");
        assert_eq!(origin.description, "git@github.com:pawsh/pawsh.git");
        assert!(remotes.iter().any(|r| r.label == "upstream"));

        // Refs union includes HEAD, branches, tags, remotes.
        let refs = collect_git_refs(&nested_cwd);
        assert!(refs.iter().any(|r| r.label == "HEAD"));
        assert!(refs.iter().any(|r| r.label == "feature/auth"));
        assert!(refs.iter().any(|r| r.label == "v1.2.0"));
        assert!(refs.iter().any(|r| r.label == "origin"));

        // Stashes ordered newest-first as stash@{0}, stash@{1}.
        let stashes = collect_git_stashes(&nested_cwd);
        assert_eq!(stashes.len(), 2);
        assert_eq!(stashes[0].label, "stash@{0}");
        assert!(stashes[0].description.contains("newest stash"));
        assert_eq!(stashes[1].label, "stash@{1}");
        assert!(stashes[1].description.contains("older stash"));

        // Worktree `.git` file with `gitdir:` and `commondir`.
        let wt_dir = root.path().join("linked-worktree");
        let wt_meta_dir = dot_git.join("worktrees/linked");
        fs::create_dir_all(&wt_dir).expect("mkdir wt");
        fs::create_dir_all(&wt_meta_dir).expect("mkdir wt_meta");
        fs::write(wt_meta_dir.join("HEAD"), "ref: refs/heads/main\n").expect("wt HEAD");
        fs::write(wt_meta_dir.join("commondir"), "../..\n").expect("wt commondir");
        fs::write(
            wt_dir.join(".git"),
            format!("gitdir: {}\n", wt_meta_dir.display()),
        )
        .expect("wt .git file");

        let wt_branches = collect_git_branches(&wt_dir);
        assert_eq!(wt_branches[0].label, "main");
        assert_eq!(wt_branches[0].detail.as_deref(), Some("HEAD"));
        assert!(wt_branches.iter().any(|b| b.label == "feature/auth"));

        // Porcelain v1 parsing.
        let porcelain = " M src/main.rs\n?? new_file.txt\nR  old.rs -> renamed.rs\nA  staged.rs\n";
        let modified = parse_git_status_porcelain(porcelain);
        assert_eq!(modified.len(), 4);
        assert_eq!(modified[0].label, "src/main.rs");
        assert_eq!(modified[0].detail.as_deref(), Some("M"));
        assert_eq!(modified[1].label, "new_file.txt");
        assert_eq!(modified[1].detail.as_deref(), Some("??"));
        assert_eq!(modified[2].label, "renamed.rs");
        assert_eq!(modified[2].detail.as_deref(), Some("R"));
    }

    #[test]
    fn project_providers_parse_cargo_npm_make_just_and_compose() {
        let proj = TempDirGuard::new("project");

        // Workspace Cargo.toml + member crate + bins/examples/features.
        fs::create_dir_all(proj.path().join("crates/core/src/bin")).expect("mkdir member");
        fs::create_dir_all(proj.path().join("crates/core/examples")).expect("mkdir examples");
        fs::write(
            proj.path().join("Cargo.toml"),
            "[workspace]\nmembers = [\n  \"crates/*\",\n]\n",
        )
        .expect("write root Cargo.toml");
        fs::write(
            proj.path().join("crates/core/Cargo.toml"),
            "[package]\nname = \"my-core\"\nversion = \"0.1.0\"\n\n\
             [[bin]]\nname = \"pawsh-cli\"\n\n\
             [[example]]\nname = \"demo\"\n\n\
             [features]\ndefault = [\"tls\"]\ntls = [\"rustls\"]\nmetrics = []\n",
        )
        .expect("write member Cargo.toml");
        fs::write(
            proj.path().join("crates/core/src/main.rs"),
            "fn main() {}\n",
        )
        .expect("main.rs");
        fs::write(
            proj.path().join("crates/core/src/bin/extra_tool.rs"),
            "fn main() {}\n",
        )
        .expect("extra_tool.rs");
        fs::write(
            proj.path().join("crates/core/examples/bench_ex.rs"),
            "fn main() {}\n",
        )
        .expect("bench_ex.rs");

        let member_dir = proj.path().join("crates/core");
        let pkgs = collect_cargo_packages(&member_dir);
        assert!(pkgs.iter().any(|p| p.label == "my-core"));
        let bins = collect_cargo_bins(&member_dir);
        assert!(bins.iter().any(|b| b.label == "pawsh-cli"));
        assert!(bins.iter().any(|b| b.label == "my-core"));
        assert!(bins.iter().any(|b| b.label == "extra_tool"));
        let examples = collect_cargo_examples(&member_dir);
        assert!(examples.iter().any(|e| e.label == "demo"));
        assert!(examples.iter().any(|e| e.label == "bench_ex"));
        let features = collect_cargo_features(&member_dir);
        assert!(
            features
                .iter()
                .any(|f| f.label == "default" && f.is_primary)
        );
        assert!(features.iter().any(|f| f.label == "tls"));
        assert!(features.iter().any(|f| f.label == "metrics"));

        // package.json (with decoy nested `scripts` inside `dependencies` to verify top-level only).
        fs::write(
            proj.path().join("package.json"),
            r#"{
              "name": "web-app",
              "dependencies": { "scripts": "1.0.0" },
              "scripts": {
                "dev": "vite --port 3000",
                "build": "tsc && vite build",
                "test": "vitest run"
              }
            }"#,
        )
        .expect("write package.json");
        let scripts = collect_npm_scripts(&member_dir);
        assert_eq!(scripts.len(), 3);
        assert!(
            scripts
                .iter()
                .any(|s| s.label == "dev" && s.description == "vite --port 3000")
        );
        assert!(scripts.iter().any(|s| s.label == "build"));

        // Makefile.
        fs::write(
            proj.path().join("Makefile"),
            ".PHONY: build test clean\n\
             CC := gcc\n\
             # Compile all binaries\n\
             build: ## Build release artifacts\n\
             \tcargo build\n\
             test:\n\
             \tcargo test\n\
             %.o: %.c\n\
             \t$(CC) -c $<\n",
        )
        .expect("write Makefile");
        let make_targets = collect_make_targets(proj.path());
        assert!(
            make_targets
                .iter()
                .any(|t| t.label == "build" && t.description == "Build release artifacts")
        );
        assert!(make_targets.iter().any(|t| t.label == "test"));
        assert!(!make_targets.iter().any(|t| t.label == ".PHONY"));
        assert!(!make_targets.iter().any(|t| t.label == "CC"));
        assert!(!make_targets.iter().any(|t| t.label == "%.o"));

        // justfile.
        fs::write(
            proj.path().join("justfile"),
            r#"set shell := ["bash", "-cu"]
alias b := build
# Run full test suite
test filter='':
  cargo test {{filter}}
[private]
internal:
  echo hidden
_helper:
  echo hidden2
@build:
  cargo build
"#,
        )
        .expect("write justfile");
        let just_recipes = collect_just_recipes(proj.path());
        assert!(
            just_recipes
                .iter()
                .any(|r| r.label == "test" && r.description == "Run full test suite")
        );
        assert!(just_recipes.iter().any(|r| r.label == "build"));
        assert!(just_recipes.iter().any(|r| r.label == "b"));
        assert!(!just_recipes.iter().any(|r| r.label == "internal"));
        assert!(!just_recipes.iter().any(|r| r.label == "_helper"));

        // docker-compose.yml.
        fs::write(
            proj.path().join("docker-compose.yml"),
            r"version: '3.9'
services:
  api:
    image: ghcr.io/org/api:latest
    ports:
      - '8080:8080'
  db:
    image: postgres:16-alpine
volumes:
  pgdata:
",
        )
        .expect("write docker-compose.yml");
        let services = collect_docker_compose_services(proj.path());
        assert_eq!(services.len(), 2);
        assert!(
            services
                .iter()
                .any(|s| s.label == "api" && s.description == "ghcr.io/org/api:latest")
        );
        assert!(
            services
                .iter()
                .any(|s| s.label == "db" && s.description == "postgres:16-alpine")
        );
    }

    #[test]
    fn ssh_kube_systemd_signals_env_and_fish_parsers_work_cleanly() {
        let dir = TempDirGuard::new("cloud_sys");

        // SSH config with Include + cycle + wildcards + known_hosts (with hashed entry).
        let ssh_dir = dir.path().join("ssh");
        let conf_d = ssh_dir.join("conf.d");
        fs::create_dir_all(&conf_d).expect("mkdir conf.d");
        fs::write(
            ssh_dir.join("config"),
            "Include conf.d/*.conf\n\
             Host prod-web prod-api *.internal !excluded\n\
               HostName 10.0.1.5\n\
               User deploy\n\
               Port 2222\n\
             Host *\n\
               ServerAliveInterval 60\n",
        )
        .expect("write ssh config");
        // Include cycle back to main config must terminate cleanly!
        fs::write(
            conf_d.join("extra.conf"),
            "Include ../config\n\
             Host staging\n\
               HostName 192.168.10.20\n\
               User ops\n",
        )
        .expect("write extra.conf");
        fs::write(
            ssh_dir.join("known_hosts"),
            "# comment\n\
             |1|abc123hashed== ssh-ed25519 AAAA\n\
             [bastion.example.com]:2200,10.0.0.9 ssh-ed25519 AAAA\n\
             prod-web ssh-ed25519 AAAA\n",
        )
        .expect("write known_hosts");

        let ssh_hosts =
            parse_ssh_hosts_from_paths(&ssh_dir.join("config"), Some(&ssh_dir.join("known_hosts")));
        let labels: Vec<&str> = ssh_hosts.iter().map(|h| h.label.as_str()).collect();
        assert!(labels.contains(&"staging"));
        assert!(labels.contains(&"prod-web"));
        assert!(labels.contains(&"prod-api"));
        assert!(labels.contains(&"bastion.example.com"));
        assert!(labels.contains(&"10.0.0.9"));
        assert!(
            !labels
                .iter()
                .any(|l| l.contains('*') || l.starts_with('!') || l.starts_with("|1|"))
        );
        let prod = ssh_hosts
            .iter()
            .find(|h| h.label == "prod-web")
            .expect("prod-web");
        assert_eq!(prod.detail.as_deref(), Some("deploy@10.0.1.5:2222"));

        // Kubeconfig YAML.
        let kube_yaml = "\
apiVersion: v1
kind: Config
current-context: prod-cluster
contexts:
- context:
    cluster: aws-prod
    namespace: payments
    user: ops
  name: prod-cluster
- name: dev-local
  context:
    cluster: kind-dev
    namespace: sandbox
";
        let contexts = parse_kubeconfig_contexts(kube_yaml);
        assert_eq!(contexts.len(), 2);
        assert_eq!(contexts[0].label, "prod-cluster");
        assert_eq!(contexts[0].detail.as_deref(), Some("current"));
        assert!(contexts[0].description.contains("aws-prod"));
        assert!(contexts[0].description.contains("payments"));

        let namespaces = parse_kubeconfig_namespaces(kube_yaml);
        assert_eq!(namespaces[0].label, "payments");
        assert_eq!(namespaces[0].detail.as_deref(), Some("current"));
        assert!(namespaces.iter().any(|n| n.label == "sandbox"));
        assert!(namespaces.iter().any(|n| n.label == "kube-system"));

        // Systemd units dir scan (cross-platform testable).
        let sysd_dir = dir.path().join("systemd");
        fs::create_dir_all(&sysd_dir).expect("mkdir systemd");
        fs::write(sysd_dir.join("nginx.service"), "").expect("nginx.service");
        fs::write(sysd_dir.join("certbot.timer"), "").expect("certbot.timer");
        fs::write(sysd_dir.join("docker.socket"), "").expect("docker.socket");
        fs::write(sysd_dir.join("README.txt"), "").expect("README.txt");
        let units = scan_systemd_unit_dirs(&[sysd_dir.as_path()]);
        assert_eq!(units.len(), 3);
        assert!(
            units
                .iter()
                .any(|u| u.label == "nginx.service" && u.detail.as_deref() == Some("service"))
        );
        assert!(
            units
                .iter()
                .any(|u| u.label == "certbot.timer" && u.detail.as_deref() == Some("timer"))
        );
        assert!(
            units
                .iter()
                .any(|u| u.label == "docker.socket" && u.detail.as_deref() == Some("socket"))
        );

        // POSIX signals.
        let signals = static_posix_signals();
        assert!(
            signals
                .iter()
                .any(|s| s.label == "TERM" && s.detail.as_deref() == Some("sig 15"))
        );
        assert!(
            signals
                .iter()
                .any(|s| s.label == "KILL" && s.detail.as_deref() == Some("sig 9"))
        );

        // Env vars formatting per style.
        let mut env = SessionEnvSnapshot::local_default();
        env.env_vars = Arc::from([
            EnvVarEntry {
                name: Arc::from("HOME"),
                preview: Some(Arc::from("/home/dev")),
            },
            EnvVarEntry {
                name: Arc::from("API_TOKEN"),
                preview: None,
            },
        ]);
        let dollar = complete_env_vars(&env, EnvVarStyle::Dollar);
        assert_eq!(dollar[0].insert_text, "$HOME");
        assert_eq!(dollar[0].description, "/home/dev");
        assert_eq!(dollar[1].detail.as_deref(), Some("redacted"));
        assert_eq!(
            complete_env_vars(&env, EnvVarStyle::DollarBrace)[0].insert_text,
            "${HOME}"
        );
        assert_eq!(
            complete_env_vars(&env, EnvVarStyle::PowerShellEnv)[0].insert_text,
            "$env:HOME"
        );
        assert_eq!(
            complete_env_vars(&env, EnvVarStyle::CmdPercent)[0].insert_text,
            "%HOME%"
        );

        // Read-only Fish completion file parsing.
        let fish_script = r"
# Custom tool completions
complete -c rg -s i -l ignore-case -d 'Case insensitive search'
complete -c rg -s g --long-option glob -r -d 'Include/exclude files matching glob'
complete -c rg --long-option=json --description='Print results in JSON Lines format'
complete -c othercmd -s x -l ignore -d 'Different command must be ignored'
complete -c rg -s t \
  -l type -x -d 'Only search files matching TYPE'
";
        let hints = parse_fish_completions("rg", fish_script);
        assert_eq!(hints.len(), 4);
        assert_eq!(hints[0].short.as_deref(), Some("-i"));
        assert_eq!(hints[0].long.as_deref(), Some("--ignore-case"));
        assert!(!hints[0].takes_value);
        assert_eq!(hints[0].description, "Case insensitive search");

        assert_eq!(hints[1].short.as_deref(), Some("-g"));
        assert_eq!(hints[1].long.as_deref(), Some("--glob"));
        assert!(hints[1].takes_value);

        assert_eq!(hints[2].long.as_deref(), Some("--json"));
        assert_eq!(hints[2].description, "Print results in JSON Lines format");

        assert_eq!(hints[3].short.as_deref(), Some("-t"));
        assert_eq!(hints[3].long.as_deref(), Some("--type"));
        assert!(hints[3].takes_value);
    }

    #[test]
    fn remote_session_never_leaks_local_project_providers() {
        let proj = TempDirGuard::new("remote_iso");
        fs::write(proj.path().join("Makefile"), "build:\n\techo hi\n").expect("Makefile");
        let remote_env = SessionEnvSnapshot::remote_default();
        let mut reg = DynamicProviderRegistry::new();
        for kind in [
            DynamicProviderKind::MakeTargets,
            DynamicProviderKind::SshHosts,
            DynamicProviderKind::GitBranches,
        ] {
            let res = reg.query(kind, Some(proj.str_path()), &remote_env, true, None);
            assert!(
                res.candidates.is_empty(),
                "remote session leaked local provider {kind:?}"
            );
            assert!(!res.loading);
        }

        // Porcelain parser guards against malformed multi-byte UTF-8 lines and relativizes subdirs.
        let weird =
            parse_git_status_porcelain("中文file\n🚀x\n M src/ui/popup.rs\n?? Cargo.toml\n");
        assert_eq!(weird.len(), 2);
        let root = proj.path();
        let subdir = root.join("src").join("ui");
        fs::create_dir_all(&subdir).expect("mkdir src/ui");
        let rel = parse_git_status_porcelain_for_cwd(
            " M src/ui/popup.rs\n?? Cargo.toml\n M src/engine.rs\n",
            Some((root, &subdir)),
        );
        let labels: Vec<&str> = rel.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels, vec!["popup.rs", "../../Cargo.toml", "../engine.rs"]);
    }
}
