//! OpenSSH client config line tokenizer, `Include` block parser, directive decoder,
//! glob pattern matcher, and token expander.

use crate::ssh_config::match_eval::{MatchCondition, MatchEvalState};
use crate::tunnels::TunnelSpec;
use crate::types::{AddKeysToAgent, RequestTty, StrictHostKeyChecking};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Maximum depth for nested OpenSSH `Include` directives to prevent runaway recursion.
const MAX_INCLUDE_DEPTH: usize = 8;

/// Scope predicate guarding a parsed OpenSSH config block or conditional `Include`.
#[derive(Clone, Debug)]
pub(crate) enum BlockScope {
    Global,
    Host(Vec<String>),
    Match(MatchCondition),
}

impl BlockScope {
    pub(crate) fn is_canonical(&self) -> bool {
        matches!(self, Self::Match(cond) if cond.canonical)
    }

    pub(crate) fn uses_local_network(&self) -> bool {
        matches!(self, Self::Match(cond) if cond.uses_local_network())
    }

    pub(crate) fn matches_as_guard(&self, state: &MatchEvalState<'_>) -> bool {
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

/// Tri-state for directives that support an explicit `"none"` clearing value (`ProxyJump`,
/// `ProxyCommand`, `RemoteCommand`, `ConnectTimeout`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TriState<T> {
    Unset,
    Cleared,
    Set(T),
}

impl<T> TriState<T> {
    #[inline]
    pub(crate) fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    #[inline]
    pub(crate) fn into_option(self) -> Option<T> {
        match self {
            Self::Set(v) => Some(v),
            Self::Unset | Self::Cleared => None,
        }
    }
}

/// A parsed `Host`, `Match`, or implicit global configuration block.
#[derive(Clone, Debug)]
pub(crate) struct HostBlock {
    pub(crate) scope: BlockScope,
    pub(crate) enclosing_guards: Vec<BlockScope>,
    pub(crate) source_file: Option<PathBuf>,
    pub(crate) disabled: bool,
    pub(crate) host_name: Option<String>,
    pub(crate) user: Option<String>,
    pub(crate) port: Option<u16>,
    pub(crate) identity_files: Vec<String>,
    pub(crate) certificate_files: Vec<String>,
    pub(crate) identity_agent: Option<String>,
    pub(crate) identities_only: Option<bool>,
    pub(crate) forward_agent: Option<bool>,
    pub(crate) forward_x11: Option<bool>,
    pub(crate) forward_x11_trusted: Option<bool>,
    pub(crate) forward_x11_timeout: Option<u64>,
    pub(crate) proxy_jump: TriState<String>,
    pub(crate) proxy_command: TriState<String>,
    pub(crate) set_env: Vec<(String, String)>,
    pub(crate) send_env: Vec<String>,
    pub(crate) gssapi_authentication: Option<bool>,
    pub(crate) gssapi_delegate_credentials: Option<bool>,
    pub(crate) strict_host_key_checking: Option<StrictHostKeyChecking>,
    pub(crate) user_known_hosts_files: Option<Vec<String>>,
    pub(crate) global_known_hosts_files: Option<Vec<String>>,
    pub(crate) host_key_alias: Option<String>,
    pub(crate) connect_timeout: TriState<u64>,
    pub(crate) connection_attempts: Option<u8>,
    pub(crate) remote_command: TriState<String>,
    pub(crate) request_tty: Option<RequestTty>,
    pub(crate) add_keys_to_agent: Option<AddKeysToAgent>,
    pub(crate) ciphers: Option<String>,
    pub(crate) kex_algorithms: Option<String>,
    pub(crate) host_key_algorithms: Option<String>,
    pub(crate) macs: Option<String>,
    pub(crate) pubkey_accepted_algorithms: Option<String>,
    pub(crate) tag: Option<String>,
    pub(crate) server_alive_interval: Option<u64>,
    pub(crate) server_alive_count_max: Option<usize>,
    pub(crate) local_forwards: Vec<String>,
    pub(crate) remote_forwards: Vec<String>,
    pub(crate) dynamic_forwards: Vec<String>,
}

impl HostBlock {
    pub(crate) fn global(enclosing_guards: Vec<BlockScope>, source_file: Option<PathBuf>) -> Self {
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
            proxy_jump: TriState::Unset,
            proxy_command: TriState::Unset,
            set_env: Vec::new(),
            send_env: Vec::new(),
            gssapi_authentication: None,
            gssapi_delegate_credentials: None,
            strict_host_key_checking: None,
            user_known_hosts_files: None,
            global_known_hosts_files: None,
            host_key_alias: None,
            connect_timeout: TriState::Unset,
            connection_attempts: None,
            remote_command: TriState::Unset,
            request_tty: None,
            add_keys_to_agent: None,
            ciphers: None,
            kex_algorithms: None,
            host_key_algorithms: None,
            macs: None,
            pubkey_accepted_algorithms: None,
            tag: None,
            server_alive_interval: None,
            server_alive_count_max: None,
            local_forwards: Vec::new(),
            remote_forwards: Vec::new(),
            dynamic_forwards: Vec::new(),
        }
    }

    pub(crate) fn with_scope(
        scope: BlockScope,
        enclosing_guards: Vec<BlockScope>,
        source_file: Option<PathBuf>,
    ) -> Self {
        Self {
            scope,
            ..Self::global(enclosing_guards, source_file)
        }
    }

    pub(crate) fn disabled(
        enclosing_guards: Vec<BlockScope>,
        source_file: Option<PathBuf>,
    ) -> Self {
        Self {
            disabled: true,
            ..Self::global(enclosing_guards, source_file)
        }
    }

    pub(crate) fn is_canonical_pass_block(&self) -> bool {
        self.scope.is_canonical() || self.enclosing_guards.iter().any(BlockScope::is_canonical)
    }

    pub(crate) fn uses_local_network(&self) -> bool {
        self.scope.uses_local_network()
            || self
                .enclosing_guards
                .iter()
                .any(BlockScope::uses_local_network)
    }

    pub(crate) fn matches(&self, state: &MatchEvalState<'_>) -> bool {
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

/// Shared mutable accumulator threaded across recursive OpenSSH `Include` expansion.
pub(crate) struct ParseAcc<'a> {
    pub(crate) home_dir: Option<&'a Path>,
    pub(crate) active_files: HashSet<PathBuf>,
    pub(crate) watched_files: Vec<PathBuf>,
    pub(crate) watched_dirs: Vec<PathBuf>,
    pub(crate) blocks: Vec<HostBlock>,
}

impl<'a> ParseAcc<'a> {
    pub(crate) fn new(home_dir: Option<&'a Path>) -> Self {
        Self {
            home_dir,
            active_files: HashSet::new(),
            watched_files: Vec::new(),
            watched_dirs: Vec::new(),
            blocks: Vec::new(),
        }
    }
}

pub(crate) fn parse_blocks(
    contents: &str,
    base_dir: Option<&Path>,
    current_file: Option<&Path>,
    depth: usize,
    enclosing_guards: &[BlockScope],
    acc: &mut ParseAcc<'_>,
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
                acc.blocks.push(current);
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
                acc.blocks.push(current);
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
                let mut child_guards = enclosing_guards.to_vec();
                if !matches!(current.scope, BlockScope::Global) {
                    child_guards.push(current.scope.clone());
                }
                let resume_scope = current.scope.clone();
                let resume_disabled = current.disabled;
                acc.blocks.push(current);

                for pattern in split_shell_tokens(&value) {
                    let expanded = pawsh_core::fs::expand_tilde_with_home(&pattern, acc.home_dir);
                    let full_pattern = if expanded.is_absolute() {
                        expanded
                    } else {
                        base.join(expanded)
                    };
                    if let Some(inc_parent) = full_pattern.parent() {
                        acc.watched_dirs.push(inc_parent.to_path_buf());
                    }
                    for inc_path in resolve_include_paths(&pattern, base, acc.home_dir) {
                        let Ok(canon) = std::fs::canonicalize(&inc_path) else {
                            continue;
                        };
                        if !acc.active_files.insert(canon.clone()) {
                            continue;
                        }
                        acc.watched_files.push(canon.clone());
                        if let Ok(inc_contents) = std::fs::read_to_string(&canon) {
                            let inc_base = canon.parent().or(Some(base));
                            parse_blocks(
                                &inc_contents,
                                inc_base,
                                Some(canon.as_path()),
                                depth + 1,
                                &child_guards,
                                acc,
                            );
                        }
                        acc.active_files.remove(&canon);
                    }
                }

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

    acc.blocks.push(current);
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
            if block.proxy_jump.is_unset() {
                if val.eq_ignore_ascii_case("none") {
                    block.proxy_jump = TriState::Cleared;
                } else {
                    block.proxy_jump = TriState::Set(val);
                }
            }
        }
        "proxycommand" => {
            if block.proxy_command.is_unset() {
                if val.eq_ignore_ascii_case("none") {
                    block.proxy_command = TriState::Cleared;
                } else {
                    block.proxy_command = TriState::Set(raw_value.trim().to_string());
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
        "stricthostkeychecking" => {
            if block.strict_host_key_checking.is_none() {
                block.strict_host_key_checking = StrictHostKeyChecking::parse_openssh(&val);
            }
        }
        "userknownhostsfile" => {
            if block.user_known_hosts_files.is_none() {
                block.user_known_hosts_files = Some(parse_known_hosts_file_list(raw_value));
            }
        }
        "globalknownhostsfile" => {
            if block.global_known_hosts_files.is_none() {
                block.global_known_hosts_files = Some(parse_known_hosts_file_list(raw_value));
            }
        }
        "hostkeyalias" => {
            if block.host_key_alias.is_none() {
                block.host_key_alias = Some(val);
            }
        }
        "connecttimeout" => {
            if block.connect_timeout.is_unset() {
                if val.eq_ignore_ascii_case("none") {
                    block.connect_timeout = TriState::Cleared;
                } else if let Some(secs) = parse_ssh_time_format(&val)
                    && secs > 0
                {
                    block.connect_timeout = TriState::Set(secs);
                }
            }
        }
        "connectionattempts" => {
            if block.connection_attempts.is_none()
                && let Ok(n) = val.parse::<u32>()
                && n > 0
            {
                let clamped = u8::try_from(n.min(10)).unwrap_or(10);
                block.connection_attempts = Some(clamped);
            }
        }
        "remotecommand" => {
            if block.remote_command.is_unset() {
                if val.eq_ignore_ascii_case("none") {
                    block.remote_command = TriState::Cleared;
                } else {
                    block.remote_command = TriState::Set(raw_value.trim().to_string());
                }
            }
        }
        "requesttty" => {
            if block.request_tty.is_none() {
                block.request_tty = RequestTty::parse_openssh(&val);
            }
        }
        "addkeystoagent" => {
            if block.add_keys_to_agent.is_none() {
                block.add_keys_to_agent = parse_add_keys_to_agent(raw_value);
            }
        }
        "ciphers" => {
            if block.ciphers.is_none() {
                block.ciphers = Some(val);
            }
        }
        "kexalgorithms" => {
            if block.kex_algorithms.is_none() {
                block.kex_algorithms = Some(val);
            }
        }
        "hostkeyalgorithms" => {
            if block.host_key_algorithms.is_none() {
                block.host_key_algorithms = Some(val);
            }
        }
        "macs" => {
            if block.macs.is_none() {
                block.macs = Some(val);
            }
        }
        "pubkeyacceptedalgorithms" | "pubkeyacceptedkeytypes" => {
            if block.pubkey_accepted_algorithms.is_none() {
                block.pubkey_accepted_algorithms = Some(val);
            }
        }
        "tag" => {
            if block.tag.is_none() {
                block.tag = Some(val);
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

fn parse_known_hosts_file_list(raw_value: &str) -> Vec<String> {
    let tokens = split_shell_tokens(raw_value);
    if tokens.len() == 1 && tokens[0].eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    tokens
        .into_iter()
        .filter(|tok| !tok.is_empty() && !tok.eq_ignore_ascii_case("none"))
        .collect()
}

fn parse_add_keys_to_agent(raw_value: &str) -> Option<AddKeysToAgent> {
    let tokens = split_shell_tokens(raw_value);
    let first = tokens.first()?.trim().to_ascii_lowercase();
    let second_secs = tokens
        .get(1)
        .and_then(|t| parse_ssh_time_format(t))
        .filter(|&s| s > 0)
        .map(|s| u32::try_from(s.min(u64::from(u32::MAX))).unwrap_or(u32::MAX));

    match first.as_str() {
        "no" | "false" => Some(AddKeysToAgent::No),
        "yes" | "true" => Some(AddKeysToAgent::Yes),
        "confirm" => Some(AddKeysToAgent::Confirm {
            lifetime_secs: second_secs,
        }),
        "ask" => Some(AddKeysToAgent::Ask {
            lifetime_secs: second_secs,
        }),
        other => {
            let secs = parse_ssh_time_format(other)?;
            if secs == 0 {
                return Some(AddKeysToAgent::No);
            }
            let clamped = u32::try_from(secs.min(u64::from(u32::MAX))).unwrap_or(u32::MAX);
            Some(AddKeysToAgent::Timed {
                lifetime_secs: clamped,
            })
        }
    }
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

/// Parses an OpenSSH duration specification (`ForwardX11Timeout` / `AddKeysToAgent` / `sshd_config(5)`
/// TIME FORMATS) into seconds (supports plain integers and case-insensitive `s`/`m`/`h`/`d`/`w`
/// suffixes, e.g. `1200`, `20m`, `1h30m`, `0`).
pub(crate) fn parse_ssh_time_format(raw: &str) -> Option<u64> {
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

pub(crate) fn expand_hostname_tokens(raw: &str, alias: &str) -> String {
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

pub(crate) fn expand_path_tokens(
    raw: &str,
    alias: &str,
    hostname: &str,
    port: u16,
    username: &str,
    local_user: &str,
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
                Some('u') => {
                    chars.next();
                    out.push_str(local_user);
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

pub(crate) fn parse_local_or_remote_forward(raw: &str, is_local: bool) -> Option<TunnelSpec> {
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

pub(crate) fn parse_dynamic_forward(raw: &str) -> Option<TunnelSpec> {
    let (bind_host, local_port) = parse_bind_and_port(raw)?;
    Some(TunnelSpec::Dynamic {
        bind_host,
        local_port,
    })
}
