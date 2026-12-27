//! SSH hosts, systemd units, POSIX signals, session env/commands, and read-only Fish flag discovery.

use super::DynamicCandidate;
use super::DynamicFlagHint;
use super::MAX_READ_FILE_BYTES;
use super::MAX_SSH_INCLUDE_DEPTH;
use super::MAX_SYSTEMD_UNITS;
use super::read_bounded_utf8;
use super::strip_hash_comment;
use crate::parser::EnvVarStyle;
use crate::types::CompletionKind;
use crate::types::SessionEnvSnapshot;
use crate::types::ShellDialect;
use pawsh_core::glob_match_ci;
use std::collections::HashMap;
use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::path::PathBuf;

// ---------------------------------------------------------------------------
// 2. SSH Hosts (`~/.ssh/config` + `Include` + `~/.ssh/known_hosts`)
// ---------------------------------------------------------------------------

pub(super) fn collect_default_ssh_hosts() -> Vec<DynamicCandidate> {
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

// --- Systemd units (Linux only at runtime; helper testable cross-platform) ---

pub(super) fn collect_default_systemd_units() -> Vec<DynamicCandidate> {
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

pub(super) fn default_env_style(shell: ShellDialect) -> EnvVarStyle {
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

pub(super) fn complete_shell_commands(env: &SessionEnvSnapshot) -> Vec<DynamicCandidate> {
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

pub(super) fn is_safe_command_filename(cmd: &str) -> bool {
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
