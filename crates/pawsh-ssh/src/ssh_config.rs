use crate::agent::SshAgentPreference;
use crate::tunnels::{TunnelConfig, TunnelId, TunnelSpec};
use crate::types::{ProfileId, SshAuthMethod, SshProfile, SshProfileSource};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use thiserror::Error;

/// Maximum depth for nested OpenSSH `Include` directives to prevent runaway recursion.
const MAX_INCLUDE_DEPTH: usize = 8;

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

/// Optional evaluation context for [`SshConfigLoader`] (home directory for `~/` expansion
/// and local OS username for `Match localuser ...` evaluation).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfigContext {
    pub home_dir: Option<PathBuf>,
    pub local_user: Option<String>,
}

impl SshConfigContext {
    pub fn from_system() -> Self {
        Self {
            home_dir: dirs::home_dir(),
            local_user: Some(default_os_username()),
        }
    }

    pub fn with_home(home_dir: Option<PathBuf>) -> Self {
        Self {
            home_dir,
            local_user: Some(default_os_username()),
        }
    }

    pub fn with_home_and_local_user(
        home_dir: Option<PathBuf>,
        local_user: impl Into<String>,
    ) -> Self {
        Self {
            home_dir,
            local_user: Some(local_user.into()),
        }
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

    /// Loads profiles and `Include` watch metadata from an explicit OpenSSH config file path.
    pub fn load_with_metadata(path: &Path) -> Result<SshConfigLoadResult, SshConfigError> {
        let contents = std::fs::read_to_string(path).map_err(|source| SshConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let base_dir = path.parent();
        let ctx = SshConfigContext::from_system();
        let mut active_files = HashSet::new();
        if let Ok(canon) = std::fs::canonicalize(path) {
            active_files.insert(canon);
        }
        let mut watched_files: Vec<PathBuf> = vec![path.to_path_buf()];
        let mut watched_dirs: Vec<PathBuf> = Vec::new();
        if let Some(parent) = base_dir {
            watched_dirs.push(parent.to_path_buf());
        }
        let mut blocks = Vec::new();
        parse_blocks(
            &contents,
            base_dir,
            ctx.home_dir.as_deref(),
            Some(path),
            0,
            &mut active_files,
            &[],
            &mut watched_files,
            &mut watched_dirs,
            &mut blocks,
        );
        dedup_paths(&mut watched_files);
        dedup_paths(&mut watched_dirs);
        Ok(SshConfigLoadResult {
            main_path: path.to_path_buf(),
            profiles: build_profiles(&blocks, &ctx),
            watched_files,
            watched_dirs,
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
    /// `Include` files from disk.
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

    /// Parses raw OpenSSH config text using an explicit [`SshConfigContext`] (home directory and
    /// local OS username for deterministic `Match localuser` evaluation).
    pub fn parse_str_with_context(contents: &str, ctx: &SshConfigContext) -> Vec<SshProfile> {
        let mut active_files = HashSet::new();
        let mut watched_files = Vec::new();
        let mut watched_dirs = Vec::new();
        let mut blocks = Vec::new();
        parse_blocks(
            contents,
            None,
            ctx.home_dir.as_deref(),
            None,
            0,
            &mut active_files,
            &[],
            &mut watched_files,
            &mut watched_dirs,
            &mut blocks,
        );
        build_profiles(&blocks, ctx)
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
        let mut active_files = HashSet::new();
        let mut watched_files = Vec::new();
        let mut watched_dirs = Vec::new();
        let mut blocks = Vec::new();
        parse_blocks(
            contents,
            None,
            ctx.home_dir.as_deref(),
            None,
            0,
            &mut active_files,
            &[],
            &mut watched_files,
            &mut watched_dirs,
            &mut blocks,
        );
        let mut id_counts = HashMap::new();
        Some(resolve_single_profile(
            trimmed,
            None,
            &blocks,
            ctx,
            &mut id_counts,
        ))
    }
}

fn dedup_paths(paths: &mut Vec<PathBuf>) {
    let mut seen = HashSet::new();
    paths.retain(|p| seen.insert(p.clone()));
}

/// Criterion inside an OpenSSH `Match` block.
#[derive(Clone, Debug, PartialEq, Eq)]
enum MatchCriterion {
    All,
    Host {
        negated: bool,
        patterns: Vec<String>,
    },
    OriginalHost {
        negated: bool,
        patterns: Vec<String>,
    },
    User {
        negated: bool,
        patterns: Vec<String>,
    },
    LocalUser {
        negated: bool,
        patterns: Vec<String>,
    },
    /// Unsupported or intentionally disabled runtime criteria (such as `exec`) evaluate to `false`.
    Unsupported,
}

/// Parsed OpenSSH `Match` header expression (all criteria are ANDed together).
#[derive(Clone, Debug, PartialEq, Eq)]
struct MatchCondition {
    canonical: bool,
    criteria: Vec<MatchCriterion>,
}

/// Evaluation state tracked while resolving OpenSSH blocks top-to-bottom for a host alias.
struct MatchEvalState<'a> {
    original_host: &'a str,
    effective_host: &'a str,
    effective_user: &'a str,
    local_user: &'a str,
    canonical_pass: bool,
}

impl MatchCondition {
    fn parse(tokens: &[String]) -> Self {
        if tokens.is_empty() {
            return Self {
                canonical: false,
                criteria: vec![MatchCriterion::Unsupported],
            };
        }

        let mut canonical = false;
        let mut criteria = Vec::new();
        let mut idx = 0usize;

        while idx < tokens.len() {
            let raw_tok = tokens[idx].as_str();
            let (kw_raw, inline_arg) = match raw_tok.split_once('=') {
                Some((k, v)) => (k, Some(v)),
                None => (raw_tok, None),
            };
            let (negated, kw_core) = match kw_raw.strip_prefix('!') {
                Some(rest) => (true, rest.to_ascii_lowercase()),
                None => (false, kw_raw.to_ascii_lowercase()),
            };

            match kw_core.as_str() {
                "all" if !negated && inline_arg.is_none() => {
                    criteria.push(MatchCriterion::All);
                    idx += 1;
                }
                "canonical" | "final" if !negated && inline_arg.is_none() => {
                    canonical = true;
                    idx += 1;
                }
                "host" | "originalhost" | "user" | "localuser" => {
                    let arg_val = if let Some(v) = inline_arg {
                        idx += 1;
                        Some(v)
                    } else if idx + 1 < tokens.len() {
                        let v = tokens[idx + 1].as_str();
                        idx += 2;
                        Some(v)
                    } else {
                        idx += 1;
                        None
                    };
                    let Some(arg) = arg_val else {
                        criteria.push(MatchCriterion::Unsupported);
                        continue;
                    };
                    let patterns: Vec<String> = arg
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string)
                        .collect();
                    if patterns.is_empty() {
                        criteria.push(MatchCriterion::Unsupported);
                        continue;
                    }
                    let crit = match kw_core.as_str() {
                        "host" => MatchCriterion::Host { negated, patterns },
                        "originalhost" => MatchCriterion::OriginalHost { negated, patterns },
                        "user" => MatchCriterion::User { negated, patterns },
                        _ => MatchCriterion::LocalUser { negated, patterns },
                    };
                    criteria.push(crit);
                }
                "exec" | "localnetwork" | "tagged" => {
                    // Consume optional argument token so subsequent tokens don't misparse, and
                    // safely disable the block (never shell-exec during static config parsing).
                    if inline_arg.is_none() && idx + 1 < tokens.len() {
                        idx += 2;
                    } else {
                        idx += 1;
                    }
                    criteria.push(MatchCriterion::Unsupported);
                }
                _ => {
                    idx += 1;
                    criteria.push(MatchCriterion::Unsupported);
                }
            }
        }

        if criteria.is_empty() && canonical {
            criteria.push(MatchCriterion::All);
        }

        Self {
            canonical,
            criteria,
        }
    }

    fn matches(&self, state: &MatchEvalState<'_>) -> bool {
        if self.canonical != state.canonical_pass {
            return false;
        }
        if self.criteria.is_empty() {
            return false;
        }
        for crit in &self.criteria {
            let hit = match crit {
                MatchCriterion::All => true,
                MatchCriterion::Host { negated, patterns } => {
                    let m = match_comma_pattern_list(patterns, state.effective_host);
                    if *negated { !m } else { m }
                }
                MatchCriterion::OriginalHost { negated, patterns } => {
                    let m = match_comma_pattern_list(patterns, state.original_host);
                    if *negated { !m } else { m }
                }
                MatchCriterion::User { negated, patterns } => {
                    let m = match_comma_pattern_list(patterns, state.effective_user);
                    if *negated { !m } else { m }
                }
                MatchCriterion::LocalUser { negated, patterns } => {
                    let m = match_comma_pattern_list(patterns, state.local_user);
                    if *negated { !m } else { m }
                }
                MatchCriterion::Unsupported => false,
            };
            if !hit {
                return false;
            }
        }
        true
    }
}

/// Evaluates an OpenSSH `Match` comma-separated pattern list (`*.prod,!db.prod` or `!root`).
///
/// If only negated patterns appear (`!root`), OpenSSH treats the list as matching anything NOT
/// matched by a negated pattern. When positive patterns are present, at least one positive pattern
/// must match and no negated pattern may match.
fn match_comma_pattern_list(patterns: &[String], candidate: &str) -> bool {
    let mut has_positive = false;
    let mut matched_positive = false;
    for pat in patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if glob_match_ci(neg, candidate) {
                return false;
            }
        } else {
            has_positive = true;
            if glob_match_ci(pat, candidate) {
                matched_positive = true;
            }
        }
    }
    if has_positive {
        matched_positive
    } else {
        !patterns.is_empty()
    }
}

/// Scope predicate guarding a parsed OpenSSH config block or conditional `Include`.
#[derive(Clone, Debug)]
enum BlockScope {
    Global,
    Host(Vec<String>),
    Match(MatchCondition),
}

impl BlockScope {
    fn is_canonical(&self) -> bool {
        matches!(self, Self::Match(cond) if cond.canonical)
    }

    fn matches_as_guard(&self, state: &MatchEvalState<'_>) -> bool {
        match self {
            Self::Global => true,
            Self::Host(patterns) => pattern_list_matches(patterns, state.original_host),
            Self::Match(cond) => {
                let guard_state = MatchEvalState {
                    canonical_pass: cond.canonical,
                    ..*state
                };
                cond.matches(&guard_state)
            }
        }
    }
}

/// A parsed `Host`, `Match`, or implicit global configuration block.
#[derive(Clone, Debug)]
struct HostBlock {
    /// Scope header (`Global`, `Host ...`, or `Match ...`).
    scope: BlockScope,
    /// Optional enclosing `Host`/`Match` scopes inherited from a conditional `Include`.
    enclosing_guards: Vec<BlockScope>,
    /// Source OpenSSH config file where this block originated.
    source_file: Option<PathBuf>,
    /// Directives inside this block that should be ignored (e.g. empty `Host` header).
    disabled: bool,
    host_name: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    identity_files: Vec<String>,
    certificate_files: Vec<String>,
    identity_agent: Option<String>,
    identities_only: Option<bool>,
    forward_agent: Option<bool>,
    forward_x11: Option<bool>,
    forward_x11_trusted: Option<bool>,
    forward_x11_timeout: Option<u64>,
    #[allow(
        clippy::option_option,
        reason = "tri-state: unset, explicitly none, or jump spec"
    )]
    proxy_jump: Option<Option<String>>,
    #[allow(
        clippy::option_option,
        reason = "tri-state: unset, explicitly none, or command string"
    )]
    proxy_command: Option<Option<String>>,
    set_env: Vec<(String, String)>,
    send_env: Vec<String>,
    gssapi_authentication: Option<bool>,
    gssapi_delegate_credentials: Option<bool>,
    server_alive_interval: Option<u64>,
    server_alive_count_max: Option<usize>,
    local_forwards: Vec<String>,
    remote_forwards: Vec<String>,
    dynamic_forwards: Vec<String>,
}

impl HostBlock {
    fn global(enclosing_guards: Vec<BlockScope>, source_file: Option<PathBuf>) -> Self {
        Self {
            scope: BlockScope::Global,
            enclosing_guards,
            source_file,
            disabled: false,
            host_name: None,
            user: None,
            port: None,
            identity_files: Vec::new(),
            certificate_files: Vec::new(),
            identity_agent: None,
            identities_only: None,
            forward_agent: None,
            forward_x11: None,
            forward_x11_trusted: None,
            forward_x11_timeout: None,
            proxy_jump: None,
            proxy_command: None,
            set_env: Vec::new(),
            send_env: Vec::new(),
            gssapi_authentication: None,
            gssapi_delegate_credentials: None,
            server_alive_interval: None,
            server_alive_count_max: None,
            local_forwards: Vec::new(),
            remote_forwards: Vec::new(),
            dynamic_forwards: Vec::new(),
        }
    }

    fn with_scope(
        scope: BlockScope,
        enclosing_guards: Vec<BlockScope>,
        source_file: Option<PathBuf>,
    ) -> Self {
        Self {
            scope,
            ..Self::global(enclosing_guards, source_file)
        }
    }

    fn disabled(enclosing_guards: Vec<BlockScope>, source_file: Option<PathBuf>) -> Self {
        Self {
            disabled: true,
            ..Self::global(enclosing_guards, source_file)
        }
    }

    fn is_canonical_pass_block(&self) -> bool {
        self.scope.is_canonical() || self.enclosing_guards.iter().any(BlockScope::is_canonical)
    }

    fn matches(&self, state: &MatchEvalState<'_>) -> bool {
        if self.disabled {
            return false;
        }
        if self.is_canonical_pass_block() != state.canonical_pass {
            return false;
        }
        for guard in &self.enclosing_guards {
            if !guard.matches_as_guard(state) {
                return false;
            }
        }
        match &self.scope {
            BlockScope::Global => true,
            BlockScope::Host(patterns) => pattern_list_matches(patterns, state.original_host),
            BlockScope::Match(cond) => {
                let eval = MatchEvalState {
                    canonical_pass: cond.canonical,
                    ..*state
                };
                cond.matches(&eval)
            }
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "recursive Include parser threads config resolution state and output accumulators"
)]
fn parse_blocks(
    contents: &str,
    base_dir: Option<&Path>,
    home_dir: Option<&Path>,
    current_file: Option<&Path>,
    depth: usize,
    active_files: &mut HashSet<PathBuf>,
    enclosing_guards: &[BlockScope],
    watched_files: &mut Vec<PathBuf>,
    watched_dirs: &mut Vec<PathBuf>,
    out: &mut Vec<HostBlock>,
) {
    let source_file = current_file.map(Path::to_path_buf);
    let mut current = HostBlock::global(enclosing_guards.to_vec(), source_file.clone());

    for raw_line in contents.lines() {
        let Some((keyword, value)) = parse_config_line(raw_line) else {
            continue;
        };

        let kw = keyword.to_ascii_lowercase();
        match kw.as_str() {
            "host" => {
                out.push(current);
                let patterns = split_shell_tokens(&value);
                current = if patterns.is_empty() {
                    HostBlock::disabled(enclosing_guards.to_vec(), source_file.clone())
                } else {
                    HostBlock::with_scope(
                        BlockScope::Host(patterns),
                        enclosing_guards.to_vec(),
                        source_file.clone(),
                    )
                };
            }
            "match" => {
                out.push(current);
                let tokens = split_shell_tokens(&value);
                let condition = MatchCondition::parse(&tokens);
                current = HostBlock::with_scope(
                    BlockScope::Match(condition),
                    enclosing_guards.to_vec(),
                    source_file.clone(),
                );
            }
            "include" => {
                if current.disabled || depth >= MAX_INCLUDE_DEPTH {
                    continue;
                }
                let Some(base) = base_dir else {
                    continue;
                };
                // Flush the current block before inserting included blocks so file-order
                // first-match-wins precedence is preserved.
                let mut child_guards = enclosing_guards.to_vec();
                if !matches!(current.scope, BlockScope::Global) {
                    child_guards.push(current.scope.clone());
                }
                let resume_scope = current.scope.clone();
                let resume_disabled = current.disabled;
                out.push(current);

                for pattern in split_shell_tokens(&value) {
                    let expanded = pawsh_core::fs::expand_tilde_with_home(&pattern, home_dir);
                    let full_pattern = if expanded.is_absolute() {
                        expanded
                    } else {
                        base.join(expanded)
                    };
                    if let Some(inc_parent) = full_pattern.parent() {
                        watched_dirs.push(inc_parent.to_path_buf());
                    }
                    for inc_path in resolve_include_paths(&pattern, base, home_dir) {
                        let Ok(canon) = std::fs::canonicalize(&inc_path) else {
                            continue;
                        };
                        if !active_files.insert(canon.clone()) {
                            continue; // Cycle detected — skip safely.
                        }
                        watched_files.push(canon.clone());
                        if let Ok(inc_contents) = std::fs::read_to_string(&canon) {
                            let inc_base = canon.parent().or(Some(base));
                            parse_blocks(
                                &inc_contents,
                                inc_base,
                                home_dir,
                                Some(canon.as_path()),
                                depth + 1,
                                active_files,
                                &child_guards,
                                watched_files,
                                watched_dirs,
                                out,
                            );
                        }
                        active_files.remove(&canon);
                    }
                }

                // Resume a fresh continuation block with the same enclosing scope.
                current = if resume_disabled {
                    HostBlock::disabled(enclosing_guards.to_vec(), source_file.clone())
                } else {
                    HostBlock::with_scope(
                        resume_scope,
                        enclosing_guards.to_vec(),
                        source_file.clone(),
                    )
                };
            }
            _ => {
                if current.disabled {
                    continue;
                }
                apply_directive(&mut current, &kw, &value);
            }
        }
    }

    out.push(current);
}

fn apply_directive(block: &mut HostBlock, kw: &str, raw_value: &str) {
    let val = unquote_single_value(raw_value);
    if val.is_empty() {
        return;
    }

    match kw {
        "hostname" => {
            if block.host_name.is_none() {
                block.host_name = Some(val);
            }
        }
        "user" => {
            if block.user.is_none() {
                block.user = Some(val);
            }
        }
        "port" => {
            if block.port.is_none()
                && let Ok(port) = val.parse::<u16>()
                && port > 0
            {
                block.port = Some(port);
            }
        }
        "identityfile" => {
            block.identity_files.push(val);
        }
        "certificatefile" => {
            block.certificate_files.push(val);
        }
        "identityagent" => {
            if block.identity_agent.is_none() {
                block.identity_agent = Some(val);
            }
        }
        "identitiesonly" => {
            if block.identities_only.is_none() {
                block.identities_only = parse_ssh_bool(&val);
            }
        }
        "forwardagent" => {
            if block.forward_agent.is_none() {
                block.forward_agent = parse_ssh_bool(&val);
            }
        }
        "forwardx11" => {
            if block.forward_x11.is_none() {
                block.forward_x11 = parse_ssh_bool(&val);
            }
        }
        "forwardx11trusted" => {
            if block.forward_x11_trusted.is_none() {
                block.forward_x11_trusted = parse_ssh_bool(&val);
            }
        }
        "forwardx11timeout" => {
            if block.forward_x11_timeout.is_none() {
                block.forward_x11_timeout = parse_ssh_time_format(&val);
            }
        }
        "proxyjump" => {
            if block.proxy_jump.is_none() {
                if val.eq_ignore_ascii_case("none") {
                    block.proxy_jump = Some(None);
                } else {
                    block.proxy_jump = Some(Some(val));
                }
            }
        }
        "proxycommand" => {
            if block.proxy_command.is_none() {
                if val.eq_ignore_ascii_case("none") {
                    block.proxy_command = Some(None);
                } else {
                    // Preserve interior arguments/quoting verbatim for ProxyCommand execution.
                    block.proxy_command = Some(Some(raw_value.trim().to_string()));
                }
            }
        }
        "setenv" => {
            for tok in split_shell_tokens(raw_value) {
                if let Some((k, v)) = tok.split_once('=') {
                    let key = k.trim();
                    if !key.is_empty() {
                        block.set_env.push((key.to_string(), v.to_string()));
                    }
                }
            }
        }
        "sendenv" => {
            for tok in split_shell_tokens(raw_value) {
                if !tok.is_empty() {
                    block.send_env.push(tok);
                }
            }
        }
        "gssapiauthentication" => {
            if block.gssapi_authentication.is_none() {
                block.gssapi_authentication = parse_ssh_bool(&val);
            }
        }
        "gssapidelegatecredentials" => {
            if block.gssapi_delegate_credentials.is_none() {
                block.gssapi_delegate_credentials = parse_ssh_bool(&val);
            }
        }
        "serveraliveinterval" => {
            if block.server_alive_interval.is_none()
                && let Ok(secs) = val.parse::<u64>()
            {
                block.server_alive_interval = Some(secs);
            }
        }
        "serveralivecountmax" => {
            if block.server_alive_count_max.is_none()
                && let Ok(count) = val.parse::<usize>()
                && count > 0
            {
                block.server_alive_count_max = Some(count);
            }
        }
        "localforward" => {
            block.local_forwards.push(raw_value.trim().to_string());
        }
        "remoteforward" => {
            block.remote_forwards.push(raw_value.trim().to_string());
        }
        "dynamicforward" => {
            block.dynamic_forwards.push(val);
        }
        _ => {}
    }
}

fn build_profiles(blocks: &[HostBlock], ctx: &SshConfigContext) -> Vec<SshProfile> {
    // Collect unique concrete host aliases in order of first appearance.
    let mut concrete_hosts: Vec<(String, Option<PathBuf>)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let local_user = ctx.local_user.clone().unwrap_or_else(default_os_username);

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
                        effective_user: &local_user,
                        local_user: &local_user,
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

    let mut profiles = Vec::with_capacity(concrete_hosts.len());
    let mut id_counts: HashMap<String, usize> = HashMap::new();

    for (alias, source_file) in concrete_hosts {
        profiles.push(resolve_single_profile(
            &alias,
            source_file,
            blocks,
            ctx,
            &mut id_counts,
        ));
    }

    profiles
}

fn resolve_single_profile(
    alias: &str,
    source_file: Option<PathBuf>,
    blocks: &[HostBlock],
    ctx: &SshConfigContext,
    id_counts: &mut HashMap<String, usize>,
) -> SshProfile {
    let local_user = ctx.local_user.clone().unwrap_or_else(default_os_username);
    let home_dir = ctx.home_dir.as_deref();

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
    let mut proxy_jump: Option<Option<String>> = None;
    let mut proxy_command: Option<Option<String>> = None;
    let mut set_env: Vec<(String, String)> = Vec::new();
    let mut send_env: Vec<String> = Vec::new();
    let mut gssapi_authentication: Option<bool> = None;
    let mut gssapi_delegate_credentials: Option<bool> = None;
    let mut server_alive_interval: Option<u64> = None;
    let mut server_alive_count_max: Option<usize> = None;
    let mut local_forwards: Vec<String> = Vec::new();
    let mut remote_forwards: Vec<String> = Vec::new();
    let mut dynamic_forwards: Vec<String> = Vec::new();

    // OpenSSH two-pass evaluation: Pass 1 evaluates normal Host & Match blocks;
    // Pass 2 evaluates `Match canonical` / `Match final` blocks with resolved HostName/User.
    for canonical_pass in [false, true] {
        for block in blocks {
            let eff_host_owned = host_name
                .as_deref()
                .map(|h| expand_hostname_tokens(h, alias));
            let eff_host = eff_host_owned.as_deref().unwrap_or(alias);
            let eff_user = user.as_deref().unwrap_or(&local_user);
            let state = MatchEvalState {
                original_host: alias,
                effective_host: eff_host,
                effective_user: eff_user,
                local_user: &local_user,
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
            if proxy_jump.is_none() {
                proxy_jump.clone_from(&block.proxy_jump);
            }
            if proxy_command.is_none() {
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
    let resolved_user = user.unwrap_or(local_user);

    let expanded_identities: Vec<PathBuf> = identity_files_raw
        .into_iter()
        .map(|raw| {
            let tokenized = expand_path_tokens(
                &raw,
                alias,
                &resolved_host,
                resolved_port,
                &resolved_user,
                home_dir,
            );
            pawsh_core::fs::expand_tilde_with_home(&tokenized, home_dir)
        })
        .collect();
    let expanded_identity = expanded_identities.first().cloned();

    let expanded_certs: Vec<PathBuf> = certificate_files_raw
        .into_iter()
        .map(|raw| {
            let tokenized = expand_path_tokens(
                &raw,
                alias,
                &resolved_host,
                resolved_port,
                &resolved_user,
                home_dir,
            );
            pawsh_core::fs::expand_tilde_with_home(&tokenized, home_dir)
        })
        .collect();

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
    profile.jump_host = proxy_jump.flatten();
    profile.proxy_command = proxy_command.flatten();
    profile.forward_agent = forward_agent.unwrap_or(false);
    profile.forward_x11 = forward_x11.unwrap_or(false);
    profile.forward_x11_trusted = forward_x11_trusted.unwrap_or(false);
    profile.forward_x11_timeout = forward_x11_timeout;
    profile.set_env = set_env;
    profile.send_env = send_env;
    profile.gssapi_authentication = gssapi_authentication.unwrap_or(false);
    profile.gssapi_delegate_credentials = gssapi_delegate_credentials.unwrap_or(false);
    profile.keepalive_interval_secs = keepalive_interval_secs;
    profile.keepalive_max = server_alive_count_max;
    profile.tunnels = tunnels;
    profile.source = SshProfileSource::ImportedSshConfig;
    profile.ssh_config_alias = Some(alias.to_string());
    profile.ssh_config_file = source_file;
    profile.sync_with_ssh_config = true;
    profile
}

pub(crate) fn is_concrete_host_alias(pattern: &str) -> bool {
    !pattern.is_empty()
        && !pattern.starts_with('!')
        && !pattern.contains('*')
        && !pattern.contains('?')
}

/// Evaluates an OpenSSH `Host` pattern list: matches if at least one positive pattern matches
/// and no negated (`!pattern`) pattern matches.
pub(crate) fn pattern_list_matches(patterns: &[String], candidate: &str) -> bool {
    let mut matched_positive = false;
    for pat in patterns {
        if let Some(neg) = pat.strip_prefix('!') {
            if glob_match_ci(neg, candidate) {
                return false;
            }
        } else if glob_match_ci(pat, candidate) {
            matched_positive = true;
        }
    }
    matched_positive
}

/// Case-insensitive glob matcher supporting `*` (0+ chars) and `?` (1 char).
pub(crate) fn glob_match_ci(pattern: &str, text: &str) -> bool {
    if pattern.is_ascii() && text.is_ascii() {
        return glob_match_ascii_ci(pattern.as_bytes(), text.as_bytes());
    }
    let p: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    let t: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();
    glob_match_chars(&p, &t)
}

fn glob_match_ascii_ci(p: &[u8], t: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi].eq_ignore_ascii_case(&t[ti])) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }

    pi == p.len()
}

/// Case-sensitive glob matcher supporting `*` and `?` (used for filesystem `Include` globs).
fn glob_match_cs(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_chars(&p, &t)
}

fn glob_match_chars(p: &[char], t: &[char]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_ti: usize = 0;

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// Parses a single OpenSSH config line into `(keyword, raw_value)` handling comments, `=` separators,
/// and quoted tokens.
pub(crate) fn parse_config_line(raw_line: &str) -> Option<(String, String)> {
    let line = strip_comments(raw_line).trim();
    if line.is_empty() {
        return None;
    }

    // Keyword ends at first whitespace or '='.
    let split_idx = line
        .find(|c: char| c.is_ascii_whitespace() || c == '=')
        .unwrap_or(line.len());
    let keyword = line[..split_idx].trim();
    if keyword.is_empty() {
        return None;
    }

    let mut rest = line[split_idx..].trim_start();
    if let Some(after_eq) = rest.strip_prefix('=') {
        rest = after_eq.trim_start();
    }
    if rest.is_empty() {
        return None;
    }

    Some((keyword.to_string(), rest.to_string()))
}

/// Strips `#` full-line comments and unquoted inline comments preceded by whitespace.
pub(crate) fn strip_comments(line: &str) -> &str {
    let trimmed = line.trim_start();
    if trimmed.starts_with('#') {
        return "";
    }

    let mut in_single = false;
    let mut in_double = false;
    let mut prev_ws = true;
    for (idx, ch) in line.char_indices() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                prev_ws = false;
            }
            '"' if !in_single => {
                in_double = !in_double;
                prev_ws = false;
            }
            '#' if !in_single && !in_double && prev_ws => {
                return &line[..idx];
            }
            c if c.is_ascii_whitespace() => {
                prev_ws = true;
            }
            _ => {
                prev_ws = false;
            }
        }
    }
    line
}

/// Splits a directive value into whitespace-separated tokens, honoring `"..."` and `'...'` quotes.
pub(crate) fn split_shell_tokens(input: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut in_token = false;

    for ch in input.chars() {
        match ch {
            '\'' if !in_double => {
                in_single = !in_single;
                in_token = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                in_token = true;
            }
            c if c.is_ascii_whitespace() && !in_single && !in_double => {
                if in_token {
                    tokens.push(std::mem::take(&mut current));
                    in_token = false;
                }
            }
            c => {
                current.push(c);
                in_token = true;
            }
        }
    }
    if in_token {
        tokens.push(current);
    }
    tokens
}

pub(crate) fn unquote_single_value(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return trimmed[1..trimmed.len() - 1].to_string();
    }
    trimmed.to_string()
}

fn parse_ssh_bool(val: &str) -> Option<bool> {
    match val.to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" => Some(true),
        "no" | "false" | "0" => Some(false),
        _ => None,
    }
}

/// Parses an OpenSSH duration specification (`ForwardX11Timeout` / `sshd_config(5)` TIME FORMATS)
/// into seconds (supports plain integers and case-insensitive `s`/`m`/`h`/`d`/`w` suffixes, e.g.
/// `1200`, `20m`, `1h30m`, `0`).
fn parse_ssh_time_format(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let mut idx = 0usize;
    let mut total: u64 = 0;
    while idx < bytes.len() {
        let start = idx;
        while idx < bytes.len() && bytes[idx].is_ascii_digit() {
            idx += 1;
        }
        if idx == start {
            return None;
        }
        let num = s[start..idx].parse::<u64>().ok()?;
        let mult: u64 = if idx < bytes.len() {
            let unit = bytes[idx].to_ascii_lowercase();
            idx += 1;
            match unit {
                b's' => 1,
                b'm' => 60,
                b'h' => 3600,
                b'd' => 86_400,
                b'w' => 604_800,
                _ => return None,
            }
        } else {
            1
        };
        let part = num.checked_mul(mult)?;
        total = total.checked_add(part)?;
    }
    Some(total)
}

fn expand_hostname_tokens(raw: &str, alias: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.peek().copied() {
                Some('h' | 'n') => {
                    chars.next();
                    out.push_str(alias);
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn expand_path_tokens(
    raw: &str,
    alias: &str,
    hostname: &str,
    port: u16,
    username: &str,
    home_dir: Option<&Path>,
) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.peek().copied() {
                Some('h') => {
                    chars.next();
                    out.push_str(hostname);
                }
                Some('n') => {
                    chars.next();
                    out.push_str(alias);
                }
                Some('p') => {
                    chars.next();
                    out.push_str(&port.to_string());
                }
                Some('r') => {
                    chars.next();
                    out.push_str(username);
                }
                Some('d') => {
                    chars.next();
                    if let Some(h) = home_dir {
                        out.push_str(&h.to_string_lossy());
                    }
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                _ => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Resolves an OpenSSH `Include` pattern (supporting `~/`, relative paths, and filename globs).
fn resolve_include_paths(pattern: &str, base_dir: &Path, home_dir: Option<&Path>) -> Vec<PathBuf> {
    let expanded = pawsh_core::fs::expand_tilde_with_home(pattern, home_dir);
    let full_pattern = if expanded.is_absolute() {
        expanded
    } else {
        base_dir.join(expanded)
    };

    let pat_str = full_pattern.to_string_lossy();
    if !pat_str.contains('*') && !pat_str.contains('?') {
        return if full_pattern.is_file() {
            vec![full_pattern]
        } else {
            Vec::new()
        };
    }

    // Resolve glob in parent directory (supports e.g. `config.d/*`, `conf.d/*.conf`).
    let Some(parent) = full_pattern.parent() else {
        return Vec::new();
    };
    let Some(file_pat) = full_pattern.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };

    let Ok(entries) = std::fs::read_dir(parent) else {
        return Vec::new();
    };

    let mut matched: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| glob_match_cs(file_pat, name))
        })
        .collect();
    matched.sort();
    matched
}

fn parse_bind_and_port(token: &str) -> Option<(String, u16)> {
    let trimmed = token.trim();
    if let Ok(port) = trimmed.parse::<u16>() {
        return Some(("127.0.0.1".to_string(), port));
    }
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((ipv6, after)) = rest.split_once(']')
    {
        let port = after.strip_prefix(':')?.parse::<u16>().ok()?;
        return Some((ipv6.to_string(), port));
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':')
        && let Ok(port) = port_str.parse::<u16>()
    {
        let normalized_host = if host.is_empty() || host == "*" {
            "0.0.0.0".to_string()
        } else {
            host.to_string()
        };
        return Some((normalized_host, port));
    }
    None
}

fn parse_host_and_port(token: &str) -> Option<(String, u16)> {
    let trimmed = token.trim();
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((ipv6, after)) = rest.split_once(']')
    {
        let port = after.strip_prefix(':')?.parse::<u16>().ok()?;
        return Some((ipv6.to_string(), port));
    }
    let (host, port_str) = trimmed.rsplit_once(':')?;
    if host.is_empty() || host.contains(':') {
        return None;
    }
    let port = port_str.parse::<u16>().ok()?;
    Some((host.to_string(), port))
}

fn parse_local_or_remote_forward(raw: &str, is_local: bool) -> Option<TunnelSpec> {
    let tokens = split_shell_tokens(raw);
    if tokens.len() < 2 {
        return None;
    }
    let (bind_host, bind_port) = parse_bind_and_port(&tokens[0])?;
    let (target_host, target_port) = parse_host_and_port(&tokens[1])?;
    if is_local {
        Some(TunnelSpec::Local {
            bind_host,
            local_port: bind_port,
            remote_host: target_host,
            remote_port: target_port,
        })
    } else {
        Some(TunnelSpec::Remote {
            remote_bind_host: bind_host,
            remote_port: bind_port,
            local_host: target_host,
            local_port: target_port,
        })
    }
}

fn parse_dynamic_forward(raw: &str) -> Option<TunnelSpec> {
    let (bind_host, local_port) = parse_bind_and_port(raw)?;
    Some(TunnelSpec::Dynamic {
        bind_host,
        local_port,
    })
}

fn default_os_username() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "root".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "pawsh-ssh-config-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parses_multiple_hosts_and_wildcard_inheritance() {
        let cfg = r"
# Top-level comment
Host prod-api
    HostName 10.0.1.50
    User deploy

Host prod-db
    HostName 10.0.1.51

Host prod-*
    Port 2222
    IdentityFile ~/.ssh/id_prod
    ProxyJump bastion.corp.internal

Host staging-box
    HostName=staging.example.com
    User = qa
    Port = 2200
    ForwardAgent yes
    ServerAliveInterval 0

Host *
    User ubuntu
    Port 22
    IdentityFile ~/.ssh/id_default
    ServerAliveInterval 45
    ForwardAgent no
";
        let fake_home = Path::new("/Users/tester");
        let profiles = SshConfigLoader::parse_str_with_home(cfg, Some(fake_home));

        // Wildcard patterns (`prod-*`, `*`) are skipped as selectable profiles.
        assert_eq!(profiles.len(), 3);

        let api = &profiles[0];
        assert_eq!(api.name, "prod-api");
        assert_eq!(api.host, "10.0.1.50");
        assert_eq!(api.username, "deploy");
        assert_eq!(api.port, 2222);
        assert_eq!(
            api.identity_file.as_deref(),
            Some(Path::new("/Users/tester/.ssh/id_prod"))
        );
        assert_eq!(api.jump_host.as_deref(), Some("bastion.corp.internal"));
        assert_eq!(api.keepalive_interval_secs, Some(45));
        assert!(!api.forward_agent);
        assert_eq!(api.source, SshProfileSource::ImportedSshConfig);

        let db = &profiles[1];
        assert_eq!(db.name, "prod-db");
        assert_eq!(db.host, "10.0.1.51");
        assert_eq!(db.username, "ubuntu"); // inherited from Host *
        assert_eq!(db.port, 2222); // inherited from Host prod-*
        assert_eq!(
            db.identity_file.as_deref(),
            Some(Path::new("/Users/tester/.ssh/id_prod"))
        );

        let staging = &profiles[2];
        assert_eq!(staging.name, "staging-box");
        assert_eq!(staging.host, "staging.example.com");
        assert_eq!(staging.username, "qa");
        assert_eq!(staging.port, 2200);
        assert!(staging.forward_agent);
        assert_eq!(staging.keepalive_interval_secs, None); // ServerAliveInterval 0 disables keepalive
        assert_eq!(
            staging.identity_file.as_deref(),
            Some(Path::new("/Users/tester/.ssh/id_default"))
        );
    }

    #[test]
    fn handles_multi_alias_host_line_negation_comments_and_tokens() {
        let cfg = r#"
Host web1 web2 # two web nodes
    HostName %h.internal.example
    User www-data
    IdentitiesOnly yes
    IdentityFile "~/.ssh/My Keys/%n_ed25519"

Host * !web2
    ForwardAgent yes
    ProxyJump jump1

Host web2
    ProxyJump none
"#;
        let fake_home = Path::new("/home/alice");
        let profiles = SshConfigLoader::parse_str_with_home(cfg, Some(fake_home));
        assert_eq!(profiles.len(), 2);

        let web1 = &profiles[0];
        assert_eq!(web1.name, "web1");
        assert_eq!(web1.host, "web1.internal.example");
        assert!(web1.forward_agent);
        assert_eq!(web1.jump_host.as_deref(), Some("jump1"));
        assert_eq!(
            web1.identity_file.as_deref(),
            Some(Path::new("/home/alice/.ssh/My Keys/web1_ed25519"))
        );
        assert_eq!(
            web1.auth,
            SshAuthMethod::PrivateKey {
                path: PathBuf::from("/home/alice/.ssh/My Keys/web1_ed25519"),
                passphrase_protected: false,
            }
        );

        let web2 = &profiles[1];
        assert_eq!(web2.name, "web2");
        assert_eq!(web2.host, "web2.internal.example");
        assert!(!web2.forward_agent); // negated in `Host * !web2`
        assert_eq!(web2.jump_host, None);
    }

    #[test]
    fn resolves_include_directives_with_glob_and_cycle_guard() {
        let dir = unique_temp_dir("includes");
        let sub = dir.join("config.d");
        fs::create_dir_all(&sub).unwrap();

        let main_cfg = dir.join("config");
        let extra_a = sub.join("01-prod.conf");
        let extra_b = sub.join("02-cycle.conf");

        fs::write(
            &extra_a,
            "Host included-host\n    HostName 192.168.10.20\n    User ops\n",
        )
        .unwrap();
        // Deliberate cycle back to main config + missing file reference.
        fs::write(
            &extra_b,
            format!(
                "Include {}\nInclude does-not-exist.conf\nHost second-host\n    Port 2202\n",
                main_cfg.display()
            ),
        )
        .unwrap();
        fs::write(
            &main_cfg,
            "Include config.d/*.conf\n\nHost *\n    User fallback\n    ServerAliveInterval 15\n",
        )
        .unwrap();

        let profiles = SshConfigLoader::load_from_path(&main_cfg).unwrap();
        assert_eq!(profiles.len(), 2);
        assert_eq!(profiles[0].name, "included-host");
        assert_eq!(profiles[0].host, "192.168.10.20");
        assert_eq!(profiles[0].username, "ops");
        assert_eq!(profiles[0].keepalive_interval_secs, Some(15));

        assert_eq!(profiles[1].name, "second-host");
        assert_eq!(profiles[1].host, "second-host");
        assert_eq!(profiles[1].port, 2202);
        assert_eq!(profiles[1].username, "fallback");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn match_block_does_not_leak_into_previous_host() {
        let cfg = r#"
Host app
    HostName app.local
    User dev

Match exec "false"
    Port 9999
    User wrong

Host *
    Port 2222
"#;
        let profiles = SshConfigLoader::parse_str(cfg);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].port, 2222);
        assert_eq!(profiles[0].username, "dev");
    }

    #[test]
    fn evaluates_conditional_match_criteria_and_new_openssh_directives() {
        let cfg = r"
Host prod-web
    HostName web01.prod.internal
    User deploy

Host prod-db
    HostName db01.prod.internal
    User postgres

Host dev-box
    HostName dev01.lab.local
    User alice

Match host *.prod.internal,!db01.prod.internal user deploy
    Port 2222
    ProxyCommand cloudflared access ssh --hostname %h --port %p
    CertificateFile ~/.ssh/%n-cert.pub
    ForwardX11 yes
    ForwardX11Trusted yes
    SetEnv FOO=bar APP_ENV=production
    SendEnv LANG LC_*

Match originalhost prod-db localuser alice
    Port 5432
    GSSAPIAuthentication yes
    GSSAPIDelegateCredentials yes

Match canonical host *.lab.local !user root
    Port 2201
    SetEnv LAB=1

Match all
    SendEnv COLORTERM
    Port 2299
";
        let ctx =
            SshConfigContext::with_home_and_local_user(Some(PathBuf::from("/home/alice")), "alice");
        let profiles = SshConfigLoader::parse_str_with_context(cfg, &ctx);
        assert_eq!(profiles.len(), 3);

        let web = &profiles[0];
        assert_eq!(web.name, "prod-web");
        assert_eq!(web.port, 2222);
        assert_eq!(
            web.proxy_command.as_deref(),
            Some("cloudflared access ssh --hostname %h --port %p")
        );
        assert_eq!(
            web.certificate_files,
            vec![PathBuf::from("/home/alice/.ssh/prod-web-cert.pub")]
        );
        assert!(web.forward_x11);
        assert!(web.forward_x11_trusted);
        assert_eq!(
            web.set_env,
            vec![
                ("FOO".into(), "bar".into()),
                ("APP_ENV".into(), "production".into())
            ]
        );
        assert_eq!(web.send_env, vec!["LANG", "LC_*", "COLORTERM"]);
        assert!(!web.gssapi_authentication);

        let db = &profiles[1];
        assert_eq!(db.name, "prod-db");
        assert_eq!(db.port, 5432);
        assert_eq!(db.proxy_command, None); // negated in first Match
        assert!(db.gssapi_authentication);
        assert!(db.gssapi_delegate_credentials);

        let dev = &profiles[2];
        assert_eq!(dev.name, "dev-box");
        // Pass 1 hits `Match all` (Port 2299) before Pass 2 `Match canonical`,
        // so first-match-wins keeps Port 2299 while Pass 2 still fills unset SetEnv LAB=1!
        assert_eq!(dev.port, 2299);
        assert_eq!(dev.set_env, vec![("LAB".into(), "1".into())]);
    }

    #[test]
    fn match_localuser_respects_context_and_proxy_command_none_clears() {
        let cfg = r"
Host ssm-box
    HostName i-012345
    ProxyCommand none

Match host i-* localuser ops
    ProxyCommand aws ssm start-session --target %h

Match host i-* localuser !ops
    Port 2200
";
        let ctx_ops = SshConfigContext::with_home_and_local_user(None, "ops");
        let p_ops = SshConfigLoader::parse_str_with_context(cfg, &ctx_ops);
        assert_eq!(p_ops[0].proxy_command, None); // explicit `ProxyCommand none` won
        assert_eq!(p_ops[0].port, 22);

        let ctx_bob = SshConfigContext::with_home_and_local_user(None, "bob");
        let p_bob = SshConfigLoader::parse_str_with_context(cfg, &ctx_bob);
        assert_eq!(p_bob[0].port, 2200); // `!ops` matched bob!
    }

    #[test]
    fn parses_forward_x11_timeout_formats_including_zero_and_units() {
        let cfg = r"
Host x11-mins
    HostName 10.0.0.10
    ForwardX11 yes
    ForwardX11Timeout 20m

Host x11-compound
    HostName 10.0.0.11
    ForwardX11 yes
    ForwardX11Timeout 1h30m15s

Host x11-disabled
    HostName 10.0.0.12
    ForwardX11 yes
    ForwardX11Timeout 0

Host x11-invalid
    HostName 10.0.0.13
    ForwardX11 yes
    ForwardX11Timeout not-a-time
";
        let profiles = SshConfigLoader::parse_str_with_context(cfg, &SshConfigContext::default());
        assert_eq!(profiles.len(), 4);
        assert_eq!(profiles[0].forward_x11_timeout, Some(1200));
        assert_eq!(profiles[1].forward_x11_timeout, Some(5415));
        assert_eq!(profiles[2].forward_x11_timeout, Some(0));
        assert_eq!(profiles[3].forward_x11_timeout, None);

        assert_eq!(parse_ssh_time_format("2d"), Some(172_800));
        assert_eq!(parse_ssh_time_format("1w"), Some(604_800));
        assert_eq!(parse_ssh_time_format("1m30"), Some(90));
        assert_eq!(parse_ssh_time_format(""), None);
        assert_eq!(parse_ssh_time_format("-5"), None);
        assert_eq!(parse_ssh_time_format("99999999999999999999w"), None);
    }
}
