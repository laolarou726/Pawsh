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

mod docker_k8s;
mod git;
mod package_managers;
mod system;

#[cfg(test)]
mod tests;

pub use self::docker_k8s::{
    collect_docker_compose_services, parse_docker_compose_services, parse_kubeconfig_contexts,
    parse_kubeconfig_namespaces,
};
pub use self::git::{
    collect_git_branches, collect_git_modified_files, collect_git_refs, collect_git_remotes,
    collect_git_stashes, collect_git_tags, parse_git_config_remotes, parse_git_stash_reflog,
    parse_git_status_porcelain, parse_git_status_porcelain_for_cwd, relativize_git_repo_path,
};
pub use self::package_managers::{
    collect_cargo_bins, collect_cargo_examples, collect_cargo_features, collect_cargo_packages,
    collect_just_recipes, collect_make_targets, collect_npm_scripts, parse_justfile_recipes,
    parse_makefile_targets, parse_npm_scripts_json,
};
pub use self::system::{
    complete_env_vars, lookup_external_flags, parse_fish_completions, parse_known_hosts_text,
    parse_ssh_hosts_from_paths, scan_systemd_unit_dirs, static_posix_signals,
};

use self::docker_k8s::{
    collect_default_kube_contexts, collect_default_kube_namespaces, resolve_kubeconfig_paths,
};
use self::git::find_git_repo_paths;
use self::package_managers::find_ancestor_file;
use self::system::{
    collect_default_ssh_hosts, collect_default_systemd_units, complete_shell_commands,
    default_env_style, is_safe_command_filename,
};
use crate::paths::local::resolve_cwd_path;
use crate::types::CompletionItem;
use crate::types::CompletionKind;
use crate::types::DynamicProviderKind;
use crate::types::SessionEnvSnapshot;
use parking_lot::Condvar;
use parking_lot::Mutex;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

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
