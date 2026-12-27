//! OpenSSH client config (`~/.ssh/config` and `Include` files) parser, directive resolver
//! (first-match-wins), `Match` block evaluator (`host`, `originalhost`, `user`, `localuser`,
//! `canonical`/`final`, `exec`, `localnetwork`, `tagged`), and watch-snapshot metadata.

pub mod local_network;
pub mod match_eval;
mod parser;

pub use local_network::{CidrNet, enumerate_local_interface_ips, match_local_network};
pub use match_eval::{
    DEFAULT_MATCH_EXEC_TIMEOUT, MatchExecContext, MatchExecPolicy, evaluate_match_exec_async,
    expand_match_exec_command,
};
pub(crate) use parser::{
    BlockScope, HostBlock, ParseAcc, TriState, expand_hostname_tokens, expand_path_tokens,
    glob_match_ci, is_concrete_host_alias, parse_blocks, parse_config_line, parse_dynamic_forward,
    parse_local_or_remote_forward, split_shell_tokens, unquote_single_value,
};

use crate::agent::SshAgentPreference;
use crate::ssh_config::match_eval::{MatchEvalState, MatchExecCache};
use crate::tunnels::{TunnelConfig, TunnelId};
use crate::types::{
    AddKeysToAgent, ProfileId, RequestTty, SshAuthMethod, SshProfile, SshProfileSource,
    StrictHostKeyChecking,
};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, UNIX_EPOCH};
use thiserror::Error;

/// Errors returned while reading or parsing `~/.ssh/config`.
#[derive(Debug, Error)]
pub enum SshConfigError {
    #[error("I/O error reading SSH config at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

/// Result of loading `~/.ssh/config` (and any `Include`d files) with watch metadata.
#[derive(Clone, Debug)]
pub struct SshConfigLoadResult {
    pub main_path: PathBuf,
    pub profiles: Vec<SshProfile>,
    pub watched_files: Vec<PathBuf>,
    pub watched_dirs: Vec<PathBuf>,
}

/// Lightweight metadata snapshot of `~/.ssh/config`, `Include`d files, and watched `Include`
/// directories used to detect external changes without rereading full file contents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfigWatchSnapshot {
    pub entries: Vec<(PathBuf, Option<(u64, u64, u32)>)>,
}

impl SshConfigWatchSnapshot {
    /// Captures file length and modification timestamps for `main_path`, `watched_files`, and
    /// all regular file entries inside `watched_dirs`.
    pub fn capture(main_path: &Path, watched_files: &[PathBuf], watched_dirs: &[PathBuf]) -> Self {
        let mut candidates: BTreeSet<PathBuf> = BTreeSet::new();
        candidates.insert(main_path.to_path_buf());
        for f in watched_files {
            candidates.insert(f.clone());
        }
        for dir in watched_dirs {
            if let Ok(read_dir) = std::fs::read_dir(dir) {
                for entry in read_dir.filter_map(Result::ok) {
                    let path = entry.path();
                    if path.is_file() {
                        candidates.insert(path);
                    }
                }
            }
        }
        let entries = candidates
            .into_iter()
            .map(|p| {
                let stamp = file_stamp(&p);
                (p, stamp)
            })
            .collect();
        Self { entries }
    }
}

fn file_stamp(path: &Path) -> Option<(u64, u64, u32)> {
    let meta = std::fs::metadata(path).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or((0, 0), |d| (d.as_secs(), d.subsec_nanos()));
    Some((meta.len(), modified.0, modified.1))
}

/// Evaluation context for [`SshConfigLoader`] (home directory for `~/` expansion, local OS
/// username for `Match localuser`, local interface IPs for `Match localnetwork`, and explicit
/// [`MatchExecPolicy`] opt-in for `Match exec`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfigContext {
    pub home_dir: Option<PathBuf>,
    pub local_user: Option<String>,
    /// Optional explicit local network interface IP list for deterministic `Match localnetwork`
    /// evaluation. When `None`, OS interface IPs are enumerated lazily only if a `Match localnetwork`
    /// block is present in the config.
    pub local_ips: Option<Vec<IpAddr>>,
    /// Policy governing `Match exec` subprocess execution (default: [`MatchExecPolicy::Disabled`]).
    pub match_exec_policy: MatchExecPolicy,
}

impl SshConfigContext {
    pub fn from_system() -> Self {
        Self {
            home_dir: dirs::home_dir(),
            local_user: Some(default_os_username()),
            local_ips: None,
            match_exec_policy: MatchExecPolicy::Disabled,
        }
    }

    pub fn with_home(home_dir: Option<PathBuf>) -> Self {
        Self {
            home_dir,
            local_user: Some(default_os_username()),
            local_ips: None,
            match_exec_policy: MatchExecPolicy::Disabled,
        }
    }

    pub fn with_home_and_local_user(
        home_dir: Option<PathBuf>,
        local_user: impl Into<String>,
    ) -> Self {
        Self {
            home_dir,
            local_user: Some(local_user.into()),
            local_ips: None,
            match_exec_policy: MatchExecPolicy::Disabled,
        }
    }

    /// Sets explicit local network interface IP addresses for `Match localnetwork` evaluation.
    pub fn with_local_ips(mut self, local_ips: Vec<IpAddr>) -> Self {
        self.local_ips = Some(local_ips);
        self
    }

    /// Configures the [`MatchExecPolicy`] for `Match exec` evaluation.
    pub const fn with_match_exec(mut self, policy: MatchExecPolicy) -> Self {
        self.match_exec_policy = policy;
        self
    }

    /// Enables bounded `Match exec` evaluation with the default 3-second timeout.
    pub const fn with_match_exec_enabled(self) -> Self {
        self.with_match_exec(MatchExecPolicy::enabled())
    }

    /// Enables bounded `Match exec` evaluation with an explicit timeout.
    pub fn with_match_exec_timeout(self, timeout: Duration) -> Self {
        self.with_match_exec(MatchExecPolicy::with_timeout(timeout))
    }
}

/// Parses OpenSSH client config files (`~/.ssh/config`) into Pawsh [`SshProfile`] entries.
pub struct SshConfigLoader;

impl SshConfigLoader {
    /// Returns the default user `~/.ssh/config` path if a home directory is available.
    pub fn default_path() -> Option<PathBuf> {
        dirs::home_dir().map(|h| h.join(".ssh").join("config"))
    }

    /// Loads profiles from `~/.ssh/config`, returning an empty list if the file does not exist.
    pub fn load_default() -> Result<Vec<SshProfile>, SshConfigError> {
        match Self::default_path() {
            Some(path) if path.exists() => Self::load_from_path(&path),
            _ => Ok(Vec::new()),
        }
    }

    /// Loads profiles and watch metadata from the default `~/.ssh/config` path, if available.
    pub fn load_default_with_metadata() -> Result<Option<SshConfigLoadResult>, SshConfigError> {
        let Some(path) = Self::default_path() else {
            return Ok(None);
        };
        Self::load_with_metadata_if_exists(&path).map(Some)
    }

    /// Loads profiles from an explicit OpenSSH config file path, resolving `Include` directives
    /// relative to the file's parent directory (with a safe recursion depth cap).
    pub fn load_from_path(path: &Path) -> Result<Vec<SshProfile>, SshConfigError> {
        Self::load_with_metadata(path).map(|r| r.profiles)
    }

    /// Loads profiles from an explicit OpenSSH config file path using a custom [`SshConfigContext`].
    pub fn load_from_path_with_context(
        path: &Path,
        ctx: &SshConfigContext,
    ) -> Result<Vec<SshProfile>, SshConfigError> {
        Self::load_with_metadata_and_context(path, ctx).map(|r| r.profiles)
    }

    /// Loads profiles and `Include` watch metadata from an explicit OpenSSH config file path.
    pub fn load_with_metadata(path: &Path) -> Result<SshConfigLoadResult, SshConfigError> {
        let ctx = SshConfigContext::from_system();
        Self::load_with_metadata_and_context(path, &ctx)
    }

    /// Loads profiles and `Include` watch metadata from `path` with an explicit [`SshConfigContext`].
    pub fn load_with_metadata_and_context(
        path: &Path,
        ctx: &SshConfigContext,
    ) -> Result<SshConfigLoadResult, SshConfigError> {
        let contents = std::fs::read_to_string(path).map_err(|source| SshConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let base_dir = path.parent();
        let mut acc = ParseAcc::new(ctx.home_dir.as_deref());
        if let Ok(canon) = std::fs::canonicalize(path) {
            acc.active_files.insert(canon);
        }
        acc.watched_files.push(path.to_path_buf());
        if let Some(parent) = base_dir {
            acc.watched_dirs.push(parent.to_path_buf());
        }
        parse_blocks(&contents, base_dir, Some(path), 0, &[], &mut acc);
        dedup_paths(&mut acc.watched_files);
        dedup_paths(&mut acc.watched_dirs);
        Ok(SshConfigLoadResult {
            main_path: path.to_path_buf(),
            profiles: build_profiles(&acc.blocks, ctx),
            watched_files: acc.watched_files,
            watched_dirs: acc.watched_dirs,
        })
    }

    /// Loads profiles and watch metadata if `path` exists; returns an empty result ONLY on
    /// `ErrorKind::NotFound`, propagating permission/UTF-8/other I/O errors so reconciliation
    /// never mistakes an unreadable file for deleted hosts.
    pub fn load_with_metadata_if_exists(
        path: &Path,
    ) -> Result<SshConfigLoadResult, SshConfigError> {
        match Self::load_with_metadata(path) {
            Ok(res) => Ok(res),
            Err(SshConfigError::Io { source, .. })
                if source.kind() == std::io::ErrorKind::NotFound =>
            {
                let mut watched_dirs = Vec::new();
                if let Some(parent) = path.parent() {
                    watched_dirs.push(parent.to_path_buf());
                }
                Ok(SshConfigLoadResult {
                    main_path: path.to_path_buf(),
                    profiles: Vec::new(),
                    watched_files: vec![path.to_path_buf()],
                    watched_dirs,
                })
            }
            Err(err) => Err(err),
        }
    }

    /// Parses raw OpenSSH config text into [`SshProfile`] records without reading external
    /// `Include` files from disk (with `Match exec` disabled for safety).
    pub fn parse_str(contents: &str) -> Vec<SshProfile> {
        let home_dir = dirs::home_dir();
        Self::parse_str_with_home(contents, home_dir.as_deref())
    }

    /// Parses raw OpenSSH config text using an explicit home directory for `~/` expansion
    /// (useful for deterministic unit testing).
    pub fn parse_str_with_home(contents: &str, home_dir: Option<&Path>) -> Vec<SshProfile> {
        let ctx = SshConfigContext::with_home(home_dir.map(Path::to_path_buf));
        Self::parse_str_with_context(contents, &ctx)
    }

    /// Parses raw OpenSSH config text using an explicit [`SshConfigContext`].
    pub fn parse_str_with_context(contents: &str, ctx: &SshConfigContext) -> Vec<SshProfile> {
        let mut acc = ParseAcc::new(ctx.home_dir.as_deref());
        parse_blocks(contents, None, None, 0, &[], &mut acc);
        build_profiles(&acc.blocks, ctx)
    }

    /// Evaluates raw OpenSSH config text for an arbitrary target `alias` (even if `alias` is not
    /// listed as a concrete `Host` entry and only matches wildcards or `Match` blocks).
    pub fn resolve_host_config(
        contents: &str,
        alias: &str,
        ctx: &SshConfigContext,
    ) -> Option<SshProfile> {
        let trimmed = alias.trim();
        if trimmed.is_empty() {
            return None;
        }
        let mut acc = ParseAcc::new(ctx.home_dir.as_deref());
        parse_blocks(contents, None, None, 0, &[], &mut acc);
        let local_ips = resolve_local_ips_if_needed(&acc.blocks, ctx);
        let exec_cache = RefCell::new(MatchExecCache::default());
        let env = ResolveEnv {
            blocks: &acc.blocks,
            ctx,
            local_ips: &local_ips,
            exec_cache: &exec_cache,
        };
        let mut id_counts = HashMap::new();
        Some(resolve_single_profile(trimmed, None, &env, &mut id_counts))
    }

    /// Asynchronously evaluates a single `Match exec` predicate off the UI thread with a strict
    /// wall-clock timeout and `kill_on_drop(true)`.
    pub async fn evaluate_match_exec_async(
        template: &str,
        ctx: &MatchExecContext<'_>,
        timeout: Duration,
    ) -> bool {
        evaluate_match_exec_async(template, ctx, timeout).await
    }
}

fn dedup_paths(paths: &mut Vec<PathBuf>) {
    let mut seen = HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));
}

fn resolve_local_ips_if_needed(blocks: &[HostBlock], ctx: &SshConfigContext) -> Vec<IpAddr> {
    if let Some(ref explicit) = ctx.local_ips {
        return explicit.clone();
    }
    if blocks.iter().any(HostBlock::uses_local_network) {
        enumerate_local_interface_ips()
    } else {
        Vec::new()
    }
}

struct ResolveEnv<'a> {
    blocks: &'a [HostBlock],
    ctx: &'a SshConfigContext,
    local_ips: &'a [IpAddr],
    exec_cache: &'a RefCell<MatchExecCache>,
}

fn build_profiles(blocks: &[HostBlock], ctx: &SshConfigContext) -> Vec<SshProfile> {
    let mut concrete_hosts: Vec<(String, Option<PathBuf>)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let local_user = ctx.local_user.clone().unwrap_or_else(default_os_username);
    let local_ips = resolve_local_ips_if_needed(blocks, ctx);
    let exec_cache = RefCell::new(MatchExecCache::default());

    for block in blocks {
        if block.disabled {
            continue;
        }
        if let BlockScope::Host(ref patterns) = block.scope {
            for pat in patterns {
                if !is_concrete_host_alias(pat) {
                    continue;
                }
                if !block.enclosing_guards.is_empty() {
                    let probe = MatchEvalState {
                        original_host: pat,
                        effective_host: pat,
                        effective_port: 22,
                        effective_user: &local_user,
                        local_user: &local_user,
                        effective_tag: None,
                        home_dir: ctx.home_dir.as_deref(),
                        local_ips: &local_ips,
                        exec_policy: ctx.match_exec_policy,
                        exec_cache: &exec_cache,
                        canonical_pass: false,
                    };
                    if !block
                        .enclosing_guards
                        .iter()
                        .all(|g| g.matches_as_guard(&probe))
                    {
                        continue;
                    }
                }
                if seen.insert(pat.clone()) {
                    concrete_hosts.push((pat.clone(), block.source_file.clone()));
                }
            }
        }
    }

    let env = ResolveEnv {
        blocks,
        ctx,
        local_ips: &local_ips,
        exec_cache: &exec_cache,
    };
    let mut profiles = Vec::with_capacity(concrete_hosts.len());
    let mut id_counts: HashMap<String, usize> = HashMap::new();

    for (alias, source_file) in concrete_hosts {
        profiles.push(resolve_single_profile(
            &alias,
            source_file,
            &env,
            &mut id_counts,
        ));
    }

    profiles
}

fn resolve_single_profile(
    alias: &str,
    source_file: Option<PathBuf>,
    env: &ResolveEnv<'_>,
    id_counts: &mut HashMap<String, usize>,
) -> SshProfile {
    let local_user = env
        .ctx
        .local_user
        .clone()
        .unwrap_or_else(default_os_username);
    let home_dir = env.ctx.home_dir.as_deref();

    let mut host_name: Option<String> = None;
    let mut user: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut identity_files_raw: Vec<String> = Vec::new();
    let mut certificate_files_raw: Vec<String> = Vec::new();
    let mut identity_agent: Option<String> = None;
    let mut identities_only: Option<bool> = None;
    let mut forward_agent: Option<bool> = None;
    let mut forward_x11: Option<bool> = None;
    let mut forward_x11_trusted: Option<bool> = None;
    let mut forward_x11_timeout: Option<u64> = None;
    let mut proxy_jump: TriState<String> = TriState::Unset;
    let mut proxy_command: TriState<String> = TriState::Unset;
    let mut set_env: Vec<(String, String)> = Vec::new();
    let mut send_env: Vec<String> = Vec::new();
    let mut gssapi_authentication: Option<bool> = None;
    let mut gssapi_delegate_credentials: Option<bool> = None;
    let mut strict_host_key_checking: Option<StrictHostKeyChecking> = None;
    let mut user_known_hosts_raw: Option<Vec<String>> = None;
    let mut global_known_hosts_raw: Option<Vec<String>> = None;
    let mut host_key_alias: Option<String> = None;
    let mut connect_timeout: TriState<u64> = TriState::Unset;
    let mut connection_attempts: Option<u8> = None;
    let mut remote_command: TriState<String> = TriState::Unset;
    let mut request_tty: Option<RequestTty> = None;
    let mut add_keys_to_agent: Option<AddKeysToAgent> = None;
    let mut ciphers: Option<String> = None;
    let mut kex_algorithms: Option<String> = None;
    let mut host_key_algorithms: Option<String> = None;
    let mut macs: Option<String> = None;
    let mut pubkey_accepted_algorithms: Option<String> = None;
    let mut tag: Option<String> = None;
    let mut server_alive_interval: Option<u64> = None;
    let mut server_alive_count_max: Option<usize> = None;
    let mut local_forwards: Vec<String> = Vec::new();
    let mut remote_forwards: Vec<String> = Vec::new();
    let mut dynamic_forwards: Vec<String> = Vec::new();

    // OpenSSH two-pass evaluation: Pass 1 evaluates normal Host & Match blocks;
    // Pass 2 evaluates `Match canonical` / `Match final` blocks with resolved HostName/User/Tag.
    for canonical_pass in [false, true] {
        for block in env.blocks {
            let eff_host_owned = host_name
                .as_deref()
                .map(|h| expand_hostname_tokens(h, alias));
            let eff_host = eff_host_owned.as_deref().unwrap_or(alias);
            let eff_user = user.as_deref().unwrap_or(&local_user);
            let eff_port = port.unwrap_or(22);
            let state = MatchEvalState {
                original_host: alias,
                effective_host: eff_host,
                effective_port: eff_port,
                effective_user: eff_user,
                local_user: &local_user,
                effective_tag: tag.as_deref(),
                home_dir,
                local_ips: env.local_ips,
                exec_policy: env.ctx.match_exec_policy,
                exec_cache: env.exec_cache,
                canonical_pass,
            };
            if !block.matches(&state) {
                continue;
            }
            if host_name.is_none() {
                host_name.clone_from(&block.host_name);
            }
            if user.is_none() {
                user.clone_from(&block.user);
            }
            if port.is_none() {
                port = block.port;
            }
            for id_file in &block.identity_files {
                if !identity_files_raw.contains(id_file) {
                    identity_files_raw.push(id_file.clone());
                }
            }
            for cert_file in &block.certificate_files {
                if !certificate_files_raw.contains(cert_file) {
                    certificate_files_raw.push(cert_file.clone());
                }
            }
            if identity_agent.is_none() {
                identity_agent.clone_from(&block.identity_agent);
            }
            if identities_only.is_none() {
                identities_only = block.identities_only;
            }
            if forward_agent.is_none() {
                forward_agent = block.forward_agent;
            }
            if forward_x11.is_none() {
                forward_x11 = block.forward_x11;
            }
            if forward_x11_trusted.is_none() {
                forward_x11_trusted = block.forward_x11_trusted;
            }
            if forward_x11_timeout.is_none() {
                forward_x11_timeout = block.forward_x11_timeout;
            }
            if proxy_jump.is_unset() && !block.proxy_jump.is_unset() {
                proxy_jump.clone_from(&block.proxy_jump);
            }
            if proxy_command.is_unset() && !block.proxy_command.is_unset() {
                proxy_command.clone_from(&block.proxy_command);
            }
            for (k, v) in &block.set_env {
                if !set_env.iter().any(|(ek, _)| ek == k) {
                    set_env.push((k.clone(), v.clone()));
                }
            }
            send_env.extend(block.send_env.iter().cloned());
            if gssapi_authentication.is_none() {
                gssapi_authentication = block.gssapi_authentication;
            }
            if gssapi_delegate_credentials.is_none() {
                gssapi_delegate_credentials = block.gssapi_delegate_credentials;
            }
            if strict_host_key_checking.is_none() {
                strict_host_key_checking = block.strict_host_key_checking;
            }
            if user_known_hosts_raw.is_none() {
                user_known_hosts_raw.clone_from(&block.user_known_hosts_files);
            }
            if global_known_hosts_raw.is_none() {
                global_known_hosts_raw.clone_from(&block.global_known_hosts_files);
            }
            if host_key_alias.is_none() {
                host_key_alias.clone_from(&block.host_key_alias);
            }
            if connect_timeout.is_unset() && !block.connect_timeout.is_unset() {
                connect_timeout.clone_from(&block.connect_timeout);
            }
            if connection_attempts.is_none() {
                connection_attempts = block.connection_attempts;
            }
            if remote_command.is_unset() && !block.remote_command.is_unset() {
                remote_command.clone_from(&block.remote_command);
            }
            if request_tty.is_none() {
                request_tty = block.request_tty;
            }
            if add_keys_to_agent.is_none() {
                add_keys_to_agent = block.add_keys_to_agent;
            }
            if ciphers.is_none() {
                ciphers.clone_from(&block.ciphers);
            }
            if kex_algorithms.is_none() {
                kex_algorithms.clone_from(&block.kex_algorithms);
            }
            if host_key_algorithms.is_none() {
                host_key_algorithms.clone_from(&block.host_key_algorithms);
            }
            if macs.is_none() {
                macs.clone_from(&block.macs);
            }
            if pubkey_accepted_algorithms.is_none() {
                pubkey_accepted_algorithms.clone_from(&block.pubkey_accepted_algorithms);
            }
            if tag.is_none() {
                tag.clone_from(&block.tag);
            }
            if server_alive_interval.is_none() {
                server_alive_interval = block.server_alive_interval;
            }
            if server_alive_count_max.is_none() {
                server_alive_count_max = block.server_alive_count_max;
            }
            local_forwards.extend(block.local_forwards.iter().cloned());
            remote_forwards.extend(block.remote_forwards.iter().cloned());
            dynamic_forwards.extend(block.dynamic_forwards.iter().cloned());
        }
    }

    let resolved_host = match host_name {
        Some(h) => expand_hostname_tokens(&h, alias),
        None => alias.to_string(),
    };
    let resolved_port = port.unwrap_or(22);
    let resolved_user = user.unwrap_or_else(|| local_user.clone());

    let expand_file = |raw: String| -> PathBuf {
        let tokenized = expand_path_tokens(
            &raw,
            alias,
            &resolved_host,
            resolved_port,
            &resolved_user,
            &local_user,
            home_dir,
        );
        pawsh_core::fs::expand_tilde_with_home(&tokenized, home_dir)
    };

    let expanded_identities: Vec<PathBuf> =
        identity_files_raw.into_iter().map(&expand_file).collect();
    let expanded_identity = expanded_identities.first().cloned();
    let expanded_certs: Vec<PathBuf> = certificate_files_raw
        .into_iter()
        .map(&expand_file)
        .collect();
    let user_known_hosts_files =
        user_known_hosts_raw.map(|list| list.into_iter().map(&expand_file).collect::<Vec<_>>());
    let global_known_hosts_files =
        global_known_hosts_raw.map(|list| list.into_iter().map(&expand_file).collect::<Vec<_>>());

    let agent = match identity_agent {
        None => SshAgentPreference::Auto,
        Some(raw) if raw.eq_ignore_ascii_case("none") => SshAgentPreference::Disabled,
        Some(raw) if raw.eq_ignore_ascii_case("ssh_auth_sock") => SshAgentPreference::System,
        Some(raw) => {
            let expanded = pawsh_core::fs::expand_tilde_with_home(&raw, home_dir);
            SshAgentPreference::CustomPath { path: expanded }
        }
    };

    let auth = if identities_only == Some(true)
        && let Some(ref path) = expanded_identity
    {
        SshAuthMethod::PrivateKey {
            path: path.clone(),
            passphrase_protected: false,
        }
    } else {
        SshAuthMethod::Auto
    };

    let keepalive_interval_secs = match server_alive_interval {
        Some(0) => None,
        Some(secs) => Some(secs),
        None => Some(30),
    };

    let slug_base = format!("ssh-config:{alias}");
    let count = id_counts.entry(slug_base.clone()).or_insert(0);
    *count += 1;
    let profile_id = if *count == 1 {
        ProfileId::from_slug(slug_base)
    } else {
        ProfileId::from_slug(format!("{slug_base}-{}", *count))
    };

    let mut tunnels = Vec::new();
    for (idx, raw) in local_forwards.iter().enumerate() {
        if let Some(spec) = parse_local_or_remote_forward(raw, true) {
            tunnels.push(TunnelConfig {
                id: TunnelId::from_slug(format!("{}:L:{idx}", profile_id.as_str())),
                name: format!("{alias} {}", spec.summary()),
                profile_id: profile_id.clone(),
                spec,
                auto_start: false,
                notes: None,
            });
        }
    }
    for (idx, raw) in remote_forwards.iter().enumerate() {
        if let Some(spec) = parse_local_or_remote_forward(raw, false) {
            tunnels.push(TunnelConfig {
                id: TunnelId::from_slug(format!("{}:R:{idx}", profile_id.as_str())),
                name: format!("{alias} {}", spec.summary()),
                profile_id: profile_id.clone(),
                spec,
                auto_start: false,
                notes: None,
            });
        }
    }
    for (idx, raw) in dynamic_forwards.iter().enumerate() {
        if let Some(spec) = parse_dynamic_forward(raw) {
            tunnels.push(TunnelConfig {
                id: TunnelId::from_slug(format!("{}:D:{idx}", profile_id.as_str())),
                name: format!("{alias} {}", spec.summary()),
                profile_id: profile_id.clone(),
                spec,
                auto_start: false,
                notes: None,
            });
        }
    }

    let mut profile = SshProfile::new(alias.to_string(), resolved_host, resolved_user);
    profile.id = profile_id;
    profile.port = resolved_port;
    profile.auth = auth;
    profile.identity_file = expanded_identity;
    profile.identity_files = expanded_identities;
    profile.certificate_files = expanded_certs;
    profile.agent = agent;
    profile.jump_host = proxy_jump.into_option();
    profile.proxy_command = proxy_command.into_option();
    profile.forward_agent = forward_agent.unwrap_or(false);
    profile.forward_x11 = forward_x11.unwrap_or(false);
    profile.forward_x11_trusted = forward_x11_trusted.unwrap_or(false);
    profile.forward_x11_timeout = forward_x11_timeout;
    profile.set_env = set_env;
    profile.send_env = send_env;
    profile.gssapi_authentication = gssapi_authentication.unwrap_or(false);
    profile.gssapi_delegate_credentials = gssapi_delegate_credentials.unwrap_or(false);
    profile.strict_host_key_checking =
        strict_host_key_checking.unwrap_or(StrictHostKeyChecking::Ask);
    profile.user_known_hosts_files = user_known_hosts_files;
    profile.global_known_hosts_files = global_known_hosts_files;
    profile.host_key_alias = host_key_alias;
    profile.connect_timeout_secs = connect_timeout.into_option();
    profile.connection_attempts = connection_attempts;
    profile.remote_command = remote_command.into_option();
    profile.request_tty = request_tty.unwrap_or(RequestTty::Auto);
    profile.add_keys_to_agent = add_keys_to_agent.unwrap_or(AddKeysToAgent::No);
    profile.ciphers = ciphers;
    profile.kex_algorithms = kex_algorithms;
    profile.host_key_algorithms = host_key_algorithms;
    profile.macs = macs;
    profile.pubkey_accepted_algorithms = pubkey_accepted_algorithms;
    profile.ssh_tag = tag;
    profile.keepalive_interval_secs = keepalive_interval_secs;
    profile.keepalive_max = server_alive_count_max;
    profile.tunnels = tunnels;
    profile.source = SshProfileSource::ImportedSshConfig;
    profile.ssh_config_alias = Some(alias.to_string());
    profile.ssh_config_file = source_file;
    profile.sync_with_ssh_config = true;
    profile
}

fn default_os_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "root".to_string())
}

#[cfg(test)]
mod tests;
