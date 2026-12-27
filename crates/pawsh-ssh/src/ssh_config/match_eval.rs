//! OpenSSH `Match` block parser and evaluator supporting `all`, `canonical`/`final`,
//! `host`, `originalhost`, `user`, `localuser`, `tagged`, `localnetwork`, and bounded safe `exec`
//! (with negation `!` and compound criteria).

use crate::ssh_config::glob_match_ci;
use crate::ssh_config::local_network::match_local_network;
use std::cell::RefCell;
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

/// Default per-command timeout for `Match exec` evaluation (3 seconds).
pub const DEFAULT_MATCH_EXEC_TIMEOUT: Duration = Duration::from_secs(3);

/// Minimum allowed timeout for `Match exec` (50ms).
const MIN_MATCH_EXEC_TIMEOUT: Duration = Duration::from_millis(50);

/// Maximum allowed timeout for `Match exec` (10s).
const MAX_MATCH_EXEC_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum unique `Match exec` subprocesses spawned during a single config load pass so
/// pathological config files cannot stall startup or host discovery.
const MAX_MATCH_EXEC_INVOCATIONS: usize = 32;

/// Controls whether OpenSSH `Match exec "<cmd>"` criteria execute subprocesses.
///
/// Defaults to [`Self::Disabled`] so passive/untrusted config parsing never spawns shell
/// processes unexpectedly. Enable explicitly via [`Self::enabled`] or [`Self::with_timeout`]
/// when evaluating a trusted config off the UI thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MatchExecPolicy {
    /// Never spawn `Match exec` subprocesses; both `exec` and `!exec` evaluate to `false`.
    #[default]
    Disabled,
    /// Evaluate `Match exec` subprocesses with a strict wall-clock timeout and child kill-on-drop.
    Enabled { timeout: Duration },
}

impl MatchExecPolicy {
    /// Enables bounded `Match exec` evaluation with the default 3-second timeout.
    pub const fn enabled() -> Self {
        Self::Enabled {
            timeout: DEFAULT_MATCH_EXEC_TIMEOUT,
        }
    }

    /// Enables bounded `Match exec` evaluation with an explicit clamped timeout (`50ms..=10s`).
    pub fn with_timeout(timeout: Duration) -> Self {
        Self::Enabled {
            timeout: timeout.clamp(MIN_MATCH_EXEC_TIMEOUT, MAX_MATCH_EXEC_TIMEOUT),
        }
    }
}

/// Per-load cache and invocation budget for `Match exec` subprocesses.
#[derive(Default)]
pub(crate) struct MatchExecCache {
    results: HashMap<String, Option<bool>>,
    invocations: usize,
}

impl MatchExecCache {
    fn eval_cached(&mut self, expanded_cmd: &str, timeout: Duration) -> Option<bool> {
        if let Some(&cached) = self.results.get(expanded_cmd) {
            return cached;
        }
        if self.invocations >= MAX_MATCH_EXEC_INVOCATIONS {
            tracing::warn!(
                limit = MAX_MATCH_EXEC_INVOCATIONS,
                "Match exec invocation cap reached for this SSH config load; skipping command"
            );
            return None;
        }
        self.invocations += 1;
        let outcome = run_match_exec_sync(expanded_cmd, timeout);
        self.results.insert(expanded_cmd.to_string(), outcome);
        outcome
    }
}

/// Criterion inside an OpenSSH `Match` block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum MatchCriterion {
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
    Exec {
        negated: bool,
        command: String,
    },
    LocalNetwork {
        negated: bool,
        cidrs: Vec<String>,
    },
    Tagged {
        negated: bool,
        patterns: Vec<String>,
    },
    /// Unknown or malformed criteria evaluate cleanly to `false`.
    Unsupported,
}

/// Parsed OpenSSH `Match` header expression (all criteria are ANDed together).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MatchCondition {
    pub(crate) canonical: bool,
    pub(crate) criteria: Vec<MatchCriterion>,
}

/// Evaluation state tracked while resolving OpenSSH blocks top-to-bottom for a host alias.
pub(crate) struct MatchEvalState<'a> {
    pub(crate) original_host: &'a str,
    pub(crate) effective_host: &'a str,
    pub(crate) effective_port: u16,
    pub(crate) effective_user: &'a str,
    pub(crate) local_user: &'a str,
    pub(crate) effective_tag: Option<&'a str>,
    pub(crate) home_dir: Option<&'a Path>,
    pub(crate) local_ips: &'a [IpAddr],
    pub(crate) exec_policy: MatchExecPolicy,
    pub(crate) exec_cache: &'a RefCell<MatchExecCache>,
    pub(crate) canonical_pass: bool,
}

impl MatchCondition {
    pub(crate) fn parse(tokens: &[String]) -> Self {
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
                "host" | "originalhost" | "user" | "localuser" | "localnetwork" | "tagged" => {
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
                        "localuser" => MatchCriterion::LocalUser { negated, patterns },
                        "localnetwork" => MatchCriterion::LocalNetwork {
                            negated,
                            cidrs: patterns,
                        },
                        _ => MatchCriterion::Tagged { negated, patterns },
                    };
                    criteria.push(crit);
                }
                "exec" => {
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
                    let Some(cmd) = arg_val.map(str::trim).filter(|s| !s.is_empty()) else {
                        criteria.push(MatchCriterion::Unsupported);
                        continue;
                    };
                    criteria.push(MatchCriterion::Exec {
                        negated,
                        command: cmd.to_string(),
                    });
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

    pub(crate) fn uses_local_network(&self) -> bool {
        self.criteria
            .iter()
            .any(|c| matches!(c, MatchCriterion::LocalNetwork { .. }))
    }

    pub(crate) fn matches(&self, state: &MatchEvalState<'_>) -> bool {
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
                MatchCriterion::LocalNetwork { negated, cidrs } => {
                    let m = match_local_network(cidrs, state.local_ips);
                    if *negated { !m } else { m }
                }
                MatchCriterion::Tagged { negated, patterns } => {
                    let m = state
                        .effective_tag
                        .is_some_and(|tag| match_comma_pattern_list(patterns, tag));
                    if *negated { !m } else { m }
                }
                MatchCriterion::Exec { negated, command } => {
                    let MatchExecPolicy::Enabled { timeout } = state.exec_policy else {
                        // Static/disabled policy: never execute subprocesses and never falsely
                        // activate `!exec` blocks either.
                        return false;
                    };
                    let Ok(expanded) = expand_match_exec_command(
                        command,
                        state.original_host,
                        state.effective_host,
                        state.effective_port,
                        state.effective_user,
                        state.local_user,
                        state.home_dir,
                    ) else {
                        tracing::warn!(
                            host = %state.effective_host,
                            "refusing Match exec command with unsafe token values"
                        );
                        return false;
                    };
                    let Some(cmd_ok) = state
                        .exec_cache
                        .borrow_mut()
                        .eval_cached(&expanded, timeout)
                    else {
                        // Timeout or spawn error always evaluates to false (even for `!exec`)
                        // so broken/hanging predicates cannot unexpectedly activate blocks.
                        return false;
                    };
                    if *negated { !cmd_ok } else { cmd_ok }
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
pub(crate) fn match_comma_pattern_list(patterns: &[String], candidate: &str) -> bool {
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

fn validate_exec_token(label: &str, value: &str) -> Result<(), String> {
    const FORBIDDEN: &[char] = &[
        '\0', '\r', '\n', ';', '|', '&', '$', '`', '(', ')', '<', '>', '"', '\'', '\\', '*', '?',
    ];
    if value
        .chars()
        .any(|c| c.is_control() || FORBIDDEN.contains(&c))
    {
        return Err(format!(
            "unsafe Match exec {label} token contains shell metacharacters"
        ));
    }
    Ok(())
}

/// Safely expands OpenSSH `%` tokens (`%h`, `%p`, `%r`, `%n`, `%u`, `%d`, `%%`) inside a
/// `Match exec` command template, rejecting shell metacharacters in dynamic host/user tokens
/// (mitigating CVE-2023-51385).
pub fn expand_match_exec_command(
    template: &str,
    original_host: &str,
    effective_host: &str,
    port: u16,
    remote_user: &str,
    local_user: &str,
    home_dir: Option<&Path>,
) -> Result<String, String> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err("empty Match exec command".to_string());
    }

    validate_exec_token("original_host", original_host)?;
    validate_exec_token("host", effective_host)?;
    validate_exec_token("remote_user", remote_user)?;
    validate_exec_token("local_user", local_user)?;

    let port_str = port.to_string();
    let mut out = String::with_capacity(trimmed.len() + 24);
    let mut chars = trimmed.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.peek().copied() {
                Some('h') => {
                    chars.next();
                    out.push_str(effective_host);
                }
                Some('n') => {
                    chars.next();
                    out.push_str(original_host);
                }
                Some('p') => {
                    chars.next();
                    out.push_str(&port_str);
                }
                Some('r') => {
                    chars.next();
                    out.push_str(remote_user);
                }
                Some('u') => {
                    chars.next();
                    out.push_str(local_user);
                }
                Some('d') => {
                    chars.next();
                    if let Some(home) = home_dir {
                        out.push_str(&home.to_string_lossy());
                    }
                }
                Some('%') => {
                    chars.next();
                    out.push('%');
                }
                Some(other) => {
                    chars.next();
                    out.push('%');
                    out.push(other);
                }
                None => out.push('%'),
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

struct KillOnDropChild(Option<std::process::Child>);

impl Drop for KillOnDropChild {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Executes an expanded `Match exec` command with a strict bounded wall-clock timeout and
/// automatic child kill-on-drop.
///
/// Returns `Some(true)` on exit status 0, `Some(false)` on non-zero exit status, or `None`
/// (with a warning log) on timeout or spawn failure.
fn run_match_exec_sync(expanded_cmd: &str, timeout: Duration) -> Option<bool> {
    let clamped = timeout.clamp(MIN_MATCH_EXEC_TIMEOUT, MAX_MATCH_EXEC_TIMEOUT);

    #[cfg(unix)]
    let mut cmd = {
        let mut c = std::process::Command::new("/bin/sh");
        c.arg("-c").arg(expanded_cmd);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = std::process::Command::new("cmd");
        c.arg("/C")
            .arg(expanded_cmd)
            .creation_flags(CREATE_NO_WINDOW);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!(command = %expanded_cmd, %err, "failed to spawn OpenSSH Match exec command");
            return None;
        }
    };
    let mut guard = KillOnDropChild(Some(child));
    let deadline = Instant::now() + clamped;
    let mut poll_ms = 5u64;

    loop {
        if let Some(ref mut c) = guard.0 {
            match c.try_wait() {
                Ok(Some(status)) => {
                    guard.0 = None;
                    return Some(status.success());
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(command = %expanded_cmd, %err, "error polling OpenSSH Match exec child");
                    return None;
                }
            }
        }
        let now = Instant::now();
        if now >= deadline {
            tracing::warn!(
                command = %expanded_cmd,
                timeout_ms = clamped.as_millis(),
                "OpenSSH Match exec command timed out; killing child and returning false"
            );
            return None;
        }
        let rem = deadline.saturating_duration_since(now);
        std::thread::sleep(rem.min(Duration::from_millis(poll_ms)));
        poll_ms = (poll_ms * 2).min(25);
    }
}

/// Target connection context for OpenSSH `Match exec` token expansion (`%h`, `%p`, `%r`, `%n`,
/// `%u`, `%d`, `%%`).
#[derive(Clone, Copy, Debug)]
pub struct MatchExecContext<'a> {
    pub original_host: &'a str,
    pub effective_host: &'a str,
    pub port: u16,
    pub remote_user: &'a str,
    pub local_user: &'a str,
    pub home_dir: Option<&'a Path>,
}

/// Asynchronously evaluates an OpenSSH `Match exec` command off the UI thread using Tokio
/// (`kill_on_drop(true)` + strict wall-clock timeout).
///
/// Returns `true` on exit status 0, and `false` on non-zero exit status, timeout, unsafe tokens,
/// or spawn/wait errors (logging a warning on timeout/error/unsafe tokens).
pub async fn evaluate_match_exec_async(
    template: &str,
    ctx: &MatchExecContext<'_>,
    timeout: Duration,
) -> bool {
    let clamped = timeout.clamp(MIN_MATCH_EXEC_TIMEOUT, MAX_MATCH_EXEC_TIMEOUT);
    let expanded = match expand_match_exec_command(
        template,
        ctx.original_host,
        ctx.effective_host,
        ctx.port,
        ctx.remote_user,
        ctx.local_user,
        ctx.home_dir,
    ) {
        Ok(s) => s,
        Err(reason) => {
            tracing::warn!(%reason, "refusing async Match exec command");
            return false;
        }
    };

    #[cfg(unix)]
    let mut cmd = {
        let mut c = tokio::process::Command::new("/bin/sh");
        c.arg("-c").arg(&expanded);
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut c = tokio::process::Command::new("cmd");
        c.arg("/C").arg(&expanded).creation_flags(CREATE_NO_WINDOW);
        c
    };

    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            tracing::warn!(command = %expanded, %err, "failed to spawn async OpenSSH Match exec command");
            return false;
        }
    };

    match tokio::time::timeout(clamped, child.wait()).await {
        Ok(Ok(status)) => status.success(),
        Ok(Err(err)) => {
            tracing::warn!(command = %expanded, %err, "async OpenSSH Match exec wait failed");
            false
        }
        Err(_elapsed) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            tracing::warn!(
                command = %expanded,
                timeout_ms = clamped.as_millis(),
                "async OpenSSH Match exec command timed out; killed child"
            );
            false
        }
    }
}
