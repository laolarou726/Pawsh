use crate::types::{ProfileId, SshAuthMethod, SshProfile, SshProfileSource};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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

    /// Loads profiles from an explicit OpenSSH config file path, resolving `Include` directives
    /// relative to the file's parent directory (with a safe recursion depth cap).
    pub fn load_from_path(path: &Path) -> Result<Vec<SshProfile>, SshConfigError> {
        let contents = std::fs::read_to_string(path).map_err(|source| SshConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        let base_dir = path.parent();
        let home_dir = dirs::home_dir();
        let mut active_files = HashSet::new();
        if let Ok(canon) = std::fs::canonicalize(path) {
            active_files.insert(canon);
        }
        let mut blocks = Vec::new();
        parse_blocks(
            &contents,
            base_dir,
            home_dir.as_deref(),
            0,
            &mut active_files,
            &[],
            &mut blocks,
        );
        Ok(build_profiles(&blocks, home_dir.as_deref()))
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
        let mut active_files = HashSet::new();
        let mut blocks = Vec::new();
        parse_blocks(
            contents,
            None,
            home_dir,
            0,
            &mut active_files,
            &[],
            &mut blocks,
        );
        build_profiles(&blocks, home_dir)
    }
}

/// A parsed `Host` (or implicit global) configuration block.
#[derive(Clone, Debug)]
struct HostBlock {
    /// Positive and negative patterns on this block's `Host` directive.
    /// Empty means unconditional global scope (before the first `Host`/`Match`).
    patterns: Vec<String>,
    /// Optional enclosing `Host` pattern groups inherited from a conditional `Include`.
    enclosing_guards: Vec<Vec<String>>,
    /// Directives inside this block that should be ignored (e.g. non-`all` `Match` block).
    disabled: bool,
    host_name: Option<String>,
    user: Option<String>,
    port: Option<u16>,
    identity_files: Vec<String>,
    identities_only: Option<bool>,
    forward_agent: Option<bool>,
    proxy_jump: Option<Option<String>>,
    server_alive_interval: Option<u64>,
}

impl HostBlock {
    fn global(enclosing_guards: Vec<Vec<String>>) -> Self {
        Self {
            patterns: Vec::new(),
            enclosing_guards,
            disabled: false,
            host_name: None,
            user: None,
            port: None,
            identity_files: Vec::new(),
            identities_only: None,
            forward_agent: None,
            proxy_jump: None,
            server_alive_interval: None,
        }
    }

    fn with_patterns(patterns: Vec<String>, enclosing_guards: Vec<Vec<String>>) -> Self {
        Self {
            patterns,
            ..Self::global(enclosing_guards)
        }
    }

    fn disabled(enclosing_guards: Vec<Vec<String>>) -> Self {
        Self {
            disabled: true,
            ..Self::global(enclosing_guards)
        }
    }

    fn matches(&self, alias: &str) -> bool {
        if self.disabled {
            return false;
        }
        for guard in &self.enclosing_guards {
            if !pattern_list_matches(guard, alias) {
                return false;
            }
        }
        if self.patterns.is_empty() {
            return true;
        }
        pattern_list_matches(&self.patterns, alias)
    }
}

fn parse_blocks(
    contents: &str,
    base_dir: Option<&Path>,
    home_dir: Option<&Path>,
    depth: usize,
    active_files: &mut HashSet<PathBuf>,
    enclosing_guards: &[Vec<String>],
    out: &mut Vec<HostBlock>,
) {
    let mut current = HostBlock::global(enclosing_guards.to_vec());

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
                    HostBlock::disabled(enclosing_guards.to_vec())
                } else {
                    HostBlock::with_patterns(patterns, enclosing_guards.to_vec())
                };
            }
            "match" => {
                out.push(current);
                let tokens = split_shell_tokens(&value);
                if tokens.len() == 1 && tokens[0].eq_ignore_ascii_case("all") {
                    current =
                        HostBlock::with_patterns(vec!["*".to_string()], enclosing_guards.to_vec());
                } else {
                    // Unsupported conditional Match blocks do not bleed into previous Host blocks.
                    current = HostBlock::disabled(enclosing_guards.to_vec());
                }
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
                if !current.patterns.is_empty() {
                    child_guards.push(current.patterns.clone());
                }
                let resume_patterns = current.patterns.clone();
                let resume_disabled = current.disabled;
                out.push(current);

                for pattern in split_shell_tokens(&value) {
                    for inc_path in resolve_include_paths(&pattern, base, home_dir) {
                        let Ok(canon) = std::fs::canonicalize(&inc_path) else {
                            continue;
                        };
                        if !active_files.insert(canon.clone()) {
                            continue; // Cycle detected — skip safely.
                        }
                        if let Ok(inc_contents) = std::fs::read_to_string(&canon) {
                            let inc_base = canon.parent().or(Some(base));
                            parse_blocks(
                                &inc_contents,
                                inc_base,
                                home_dir,
                                depth + 1,
                                active_files,
                                &child_guards,
                                out,
                            );
                        }
                        active_files.remove(&canon);
                    }
                }

                // Resume a fresh continuation block with the same enclosing patterns.
                current = if resume_disabled {
                    HostBlock::disabled(enclosing_guards.to_vec())
                } else {
                    HostBlock::with_patterns(resume_patterns, enclosing_guards.to_vec())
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
        "proxyjump" => {
            if block.proxy_jump.is_none() {
                if val.eq_ignore_ascii_case("none") {
                    block.proxy_jump = Some(None);
                } else {
                    block.proxy_jump = Some(Some(val));
                }
            }
        }
        "serveraliveinterval" => {
            if block.server_alive_interval.is_none()
                && let Ok(secs) = val.parse::<u64>()
            {
                block.server_alive_interval = Some(secs);
            }
        }
        _ => {}
    }
}

fn build_profiles(blocks: &[HostBlock], home_dir: Option<&Path>) -> Vec<SshProfile> {
    // Collect unique concrete host aliases in order of first appearance.
    let mut concrete_hosts: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for block in blocks {
        if block.disabled {
            continue;
        }
        for pat in &block.patterns {
            if is_concrete_host_alias(pat) && seen.insert(pat.clone()) {
                concrete_hosts.push(pat.clone());
            }
        }
    }

    let default_user = default_os_username();
    let mut profiles = Vec::with_capacity(concrete_hosts.len());
    let mut id_counts: HashMap<String, usize> = HashMap::new();

    for alias in concrete_hosts {
        let mut host_name: Option<String> = None;
        let mut user: Option<String> = None;
        let mut port: Option<u16> = None;
        let mut identity_file: Option<String> = None;
        let mut identities_only: Option<bool> = None;
        let mut forward_agent: Option<bool> = None;
        let mut proxy_jump: Option<Option<String>> = None;
        let mut server_alive_interval: Option<u64> = None;

        for block in blocks {
            if !block.matches(&alias) {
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
            if identity_file.is_none()
                && let Some(first_id) = block.identity_files.first()
            {
                identity_file = Some(first_id.clone());
            }
            if identities_only.is_none() {
                identities_only = block.identities_only;
            }
            if forward_agent.is_none() {
                forward_agent = block.forward_agent;
            }
            if proxy_jump.is_none() {
                proxy_jump.clone_from(&block.proxy_jump);
            }
            if server_alive_interval.is_none() {
                server_alive_interval = block.server_alive_interval;
            }
        }

        let resolved_host = match host_name {
            Some(h) => expand_hostname_tokens(&h, &alias),
            None => alias.clone(),
        };
        let resolved_port = port.unwrap_or(22);
        let resolved_user = user.unwrap_or_else(|| default_user.clone());

        let expanded_identity = identity_file.map(|raw| {
            let tokenized = expand_path_tokens(
                &raw,
                &alias,
                &resolved_host,
                resolved_port,
                &resolved_user,
                home_dir,
            );
            expand_tilde(&tokenized, home_dir)
        });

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

        let mut profile = SshProfile::new(alias, resolved_host, resolved_user);
        profile.id = profile_id;
        profile.port = resolved_port;
        profile.auth = auth;
        profile.identity_file = expanded_identity;
        profile.jump_host = proxy_jump.flatten();
        profile.forward_agent = forward_agent.unwrap_or(false);
        profile.keepalive_interval_secs = keepalive_interval_secs;
        profile.source = SshProfileSource::ImportedSshConfig;
        profiles.push(profile);
    }

    profiles
}

fn is_concrete_host_alias(pattern: &str) -> bool {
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
    let p: Vec<char> = pattern.chars().map(|c| c.to_ascii_lowercase()).collect();
    let t: Vec<char> = text.chars().map(|c| c.to_ascii_lowercase()).collect();
    glob_match_chars(&p, &t)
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
fn parse_config_line(raw_line: &str) -> Option<(String, String)> {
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
fn strip_comments(line: &str) -> &str {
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
fn split_shell_tokens(input: &str) -> Vec<String> {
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

fn unquote_single_value(raw: &str) -> String {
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

fn expand_hostname_tokens(raw: &str, alias: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.peek().copied() {
                Some('h') | Some('n') => {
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

/// Expands a leading `~`, `~/...`, or `~\...` against `home_dir`.
pub(crate) fn expand_tilde(raw: &str, home_dir: Option<&Path>) -> PathBuf {
    if let Some(home) = home_dir {
        if raw == "~" {
            return home.to_path_buf();
        }
        if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\")) {
            return home.join(rest);
        }
    }
    PathBuf::from(raw)
}

/// Resolves an OpenSSH `Include` pattern (supporting `~/`, relative paths, and filename globs).
fn resolve_include_paths(pattern: &str, base_dir: &Path, home_dir: Option<&Path>) -> Vec<PathBuf> {
    let expanded = expand_tilde(pattern, home_dir);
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
        .filter_map(|e| e.ok())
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
        let cfg = r#"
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
"#;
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
}
