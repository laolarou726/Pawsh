//! Platform-tagged CLI specification catalog and exact command-line state resolver.
//!
//! Organizes declarative [`CommandSpec`] definitions across five modular catalogs:
//! - [`shells`]: POSIX/Fish builtins, PowerShell cmdlets, and Windows CMD commands.
//! - [`core_unix`]: Core Unix, text, archive, networking, and file-transfer utilities.
//! - [`dev_tools`]: Git, GitHub CLI, Cargo/Rustup, JS/TS, Python, Go, build runners, editors, DBs.
//! - [`cloud_ops`]: Docker/Compose/Podman, Kubernetes/Helm, Terraform, cloud CLIs, systemd, nginx.
//! - [`platform_pkg`]: Strict OS- and distro-tagged package managers & native platform tools.
//!
//! Also provides [`resolve_command_context`] to resolve exact subcommand chains, flag usage
//! (including combined POSIX short clusters like `-xzf`), conflict/repeat exclusion, `--`
//! end-of-options handling, pending flag values (both space-separated and `--flag=val`), and
//! live [`CommandSignature`] / [`ActiveParamHint`] construction.

pub mod cloud_ops;
pub mod core_unix;
pub mod dev_tools;
pub mod platform_pkg;
pub mod shells;

use crate::parser::{ActiveTokenKind, ParsedCommandLine};
use crate::types::{
    self, ActiveParamHint, ArgSpec, CommandSignature, CommandSpec, DistroMask, OsMask,
    PlatformFilter, SessionEnvSnapshot, ShellMask, strip_windows_exec_ext,
};
use std::collections::HashSet;
use std::sync::LazyLock;

/// Matches POSIX and Fish shells on any OS (Linux, macOS, BSD, Git Bash, and unprobed SSH),
/// while staying hidden in native PowerShell and Windows CMD sessions.
pub(crate) const POSIX_OR_FISH: PlatformFilter =
    PlatformFilter::ALL.with_shell(ShellMask::POSIX.union(ShellMask::FISH));

/// Static category slices composing the full catalog.
pub const SPEC_GROUPS: &[&[CommandSpec]] = &[
    shells::SPECS,
    core_unix::SPECS,
    dev_tools::SPECS,
    cloud_ops::SPECS,
    platform_pkg::SPECS,
];

static ALL_SPECS: LazyLock<Vec<CommandSpec>> = LazyLock::new(|| {
    let total: usize = SPEC_GROUPS.iter().map(|g| g.len()).sum();
    let mut specs = Vec::with_capacity(total);
    for group in SPEC_GROUPS {
        specs.extend_from_slice(group);
    }
    specs
});

/// Returns the complete flattened slice of all platform-tagged command specifications.
pub fn all_specs() -> &'static [CommandSpec] {
    ALL_SPECS.as_slice()
}

/// Iterates all command specifications permitted in `env` (enforcing OS, distro, shell, and
/// probed `$PATH` availability via [`SessionEnvSnapshot::allows_spec`]).
pub fn specs_for_env(env: &SessionEnvSnapshot) -> impl Iterator<Item = &'static CommandSpec> + '_ {
    all_specs().iter().filter(|spec| env.allows_spec(spec))
}

/// Looks up the best matching [`CommandSpec`] for `cmd` in `env`.
///
/// Enforces [`PlatformFilter::matches`] strictly (so e.g. `apt` returns `None` on Arch/macOS/
/// Windows and `winget` returns `None` on Linux/macOS), strips directory prefixes and Windows
/// executable extensions (`.exe`, `.cmd`, `.bat`, `.ps1`, `.com`), respects case-insensitivity
/// on Windows and PowerShell/CMD, and prefers primary names and shell/distro-specific specs.
pub fn lookup_spec(cmd: &str, env: &SessionEnvSnapshot) -> Option<&'static CommandSpec> {
    let base = cmd.rsplit(['/', '\\']).next().unwrap_or(cmd);
    let normalized = strip_windows_exec_ext(base);
    if normalized.is_empty() {
        return None;
    }

    let case_insensitive = env.os.is_case_insensitive_commands() || env.shell.is_windows_shell();

    let mut best: Option<(&'static CommandSpec, u8)> = None;

    for spec in all_specs() {
        if !spec.platform.matches(env.os, env.distro, env.shell) {
            continue;
        }

        let is_primary = names_equal(spec.name, normalized, case_insensitive);
        let is_alias = !is_primary
            && spec
                .aliases
                .iter()
                .any(|alias| names_equal(alias, normalized, case_insensitive));
        if !is_primary && !is_alias {
            continue;
        }

        let mut rank = 0u8;
        if is_primary {
            rank += 8;
        }
        if spec.platform.shell != ShellMask::ALL {
            rank += 4;
        }
        if spec.platform.distro != DistroMask::ALL {
            rank += 2;
        }
        if spec.platform.os != OsMask::ALL {
            rank += 1;
        }

        if best.is_none_or(|(_, best_rank)| rank > best_rank) {
            best = Some((spec, rank));
        }
    }

    best.map(|(spec, _)| spec)
}

#[inline]
fn names_equal(a: &str, b: &str, case_insensitive: bool) -> bool {
    if case_insensitive {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Exact resolved command-line state at the active cursor position.
#[derive(Clone, Debug)]
pub struct ResolvedCommandContext<'a> {
    pub command: &'a CommandSpec,
    pub subcommand_chain: Vec<&'a types::SubcommandSpec>,
    pub active_flags: &'a [types::FlagSpec],
    pub active_args: &'a [ArgSpec],
    pub active_subcommands: &'a [types::SubcommandSpec],
    pub positional_index: usize,
    pub used_flags: HashSet<&'static str>,
    pub pending_flag: Option<&'a types::FlagSpec>,
    pub flag_eq_byte_offset: Option<usize>,
    pub after_double_dash: bool,
}

impl<'a> ResolvedCommandContext<'a> {
    /// Returns the active [`ArgSpec`] currently being filled at the cursor:
    /// - When filling a value-taking flag (`pending_flag`), returns that flag's `value` spec.
    /// - Otherwise returns the positional [`ArgSpec`] at `positional_index`, clamping to the
    ///   final argument when `variadic == true`.
    pub fn active_arg_spec(&self) -> Option<&'a ArgSpec> {
        if let Some(flag) = self.pending_flag {
            return flag.value.as_ref();
        }
        if self.active_args.is_empty() {
            return None;
        }
        let normal = if let Some(arg) = self.active_args.get(self.positional_index) {
            Some(arg)
        } else {
            self.active_args.last().filter(|last| last.variadic)
        };
        // After `--` (e.g. `git checkout -- <path>`, `git diff -- <path>`), jump past
        // ref/branch/enum slots straight to the command's path argument slot.
        if self.after_double_dash
            && normal.is_some_and(|a| !a.source.expects_path() && !a.source.is_freeform())
            && let Some(path_arg) = self.active_args.iter().find(|a| a.source.expects_path())
        {
            return Some(path_arg);
        }
        normal
    }

    /// Returns `true` when `flag` should NOT be offered again because:
    /// - It is non-repeatable and either its short or long form is already in `used_flags`, OR
    /// - Any entry in `flag.conflicts_with` is present in `used_flags`.
    pub fn is_flag_excluded(&self, flag: &types::FlagSpec) -> bool {
        if !flag.repeatable
            && (flag.short.is_some_and(|s| self.used_flags.contains(s))
                || flag.long.is_some_and(|l| self.used_flags.contains(l)))
        {
            return true;
        }
        flag.conflicts_with
            .iter()
            .any(|conflict| self.used_flags.contains(conflict))
    }

    /// Returns all applicable flags for the active context (deepest subcommand flags first,
    /// followed by inherited parent subcommand and command-level flags, deduplicated by
    /// canonical [`types::FlagSpec::primary_token`]).
    pub fn all_applicable_flags(&self) -> Vec<&'a types::FlagSpec> {
        let mut seen: HashSet<&'static str> = HashSet::new();
        let mut out = Vec::with_capacity(self.active_flags.len() + self.command.flags.len());

        for flag in self.active_flags {
            if seen.insert(flag.primary_token()) {
                out.push(flag);
            }
        }
        for sub in self.subcommand_chain.iter().rev().skip(1) {
            for flag in sub.flags {
                if seen.insert(flag.primary_token()) {
                    out.push(flag);
                }
            }
        }
        if !self.subcommand_chain.is_empty() {
            for flag in self.command.flags {
                if seen.insert(flag.primary_token()) {
                    out.push(flag);
                }
            }
        }
        out
    }

    /// Finds a flag specification matching `token` in the active subcommand or any parent scope.
    pub fn find_flag(&self, token: &str) -> Option<&'a types::FlagSpec> {
        let case_insensitive = spec_uses_case_insensitive_flags(self.command);
        find_flag_in_scopes(
            token,
            self.command,
            &self.subcommand_chain,
            case_insensitive,
        )
    }

    /// Returns `true` when the active argument slot expects filesystem paths.
    pub fn expects_path(&self) -> bool {
        self.active_arg_spec()
            .is_some_and(|arg| arg.source.expects_path())
    }

    /// Returns `true` when the active argument slot expects directories only.
    pub fn dirs_only(&self) -> bool {
        self.active_arg_spec()
            .is_some_and(|arg| arg.source.dirs_only())
    }

    /// Formats combined short/long aliases for UI docs strips (e.g. `"-m, --message"`).
    pub fn format_flag_aliases(flag: &types::FlagSpec) -> Option<String> {
        match (flag.short, flag.long) {
            (Some(s), Some(l)) => Some(format!("{s}, {l}")),
            _ => None,
        }
    }

    /// Builds a clean live [`CommandSignature`] and [`ActiveParamHint`] for the popup header.
    pub fn build_signature(&self, context_label: Option<String>) -> CommandSignature {
        let mut command_path = String::from(self.command.name);
        for sub in &self.subcommand_chain {
            command_path.push(' ');
            command_path.push_str(sub.name);
        }

        let mut syntax = command_path.clone();
        if !self.active_flags.is_empty() || !self.command.flags.is_empty() {
            syntax.push_str(" [flags]");
        }
        if !self.active_subcommands.is_empty() {
            syntax.push_str(" <subcommand>");
        }
        for arg in self.active_args {
            syntax.push(' ');
            format_arg_placeholder(arg, &mut syntax);
        }

        let active_param = if let Some(flag) = self.pending_flag {
            flag.value.as_ref().map(|arg| ActiveParamHint {
                name: arg.name.to_string(),
                description: if arg.description.is_empty() {
                    flag.description.to_string()
                } else {
                    arg.description.to_string()
                },
                required: arg.required,
                flag_label: Some(format_flag_label(flag)),
            })
        } else {
            self.active_arg_spec().map(|arg| ActiveParamHint {
                name: arg.name.to_string(),
                description: arg.description.to_string(),
                required: arg.required,
                flag_label: None,
            })
        };

        CommandSignature {
            command_path,
            syntax,
            active_param,
            context_label,
        }
    }
}

/// Resolves the exact subcommand chain, flag usage, positional index, and pending flag value
/// for a parsed command line against the active session environment.
pub fn resolve_command_context<'a>(
    parsed: &ParsedCommandLine,
    env: &SessionEnvSnapshot,
) -> Option<ResolvedCommandContext<'a>> {
    let cmd_name = parsed.command_name.as_deref()?;
    let command: &'static CommandSpec = lookup_spec(cmd_name, env)?;

    let case_insensitive_subs =
        env.os.is_case_insensitive_commands() || env.shell.is_windows_shell();
    let case_insensitive_flags = spec_uses_case_insensitive_flags(command);
    let allow_short_clusters = !spec_is_powershell_or_cmd_only(command);

    let mut subcommand_chain: Vec<&'static types::SubcommandSpec> = Vec::new();
    let mut active_flags: &'static [types::FlagSpec] = command.flags;
    let mut active_args: &'static [ArgSpec] = command.args;
    let mut active_subcommands: &'static [types::SubcommandSpec] = command.subcommands;
    let mut positional_index = 0usize;
    let mut used_flags: HashSet<&'static str> = HashSet::new();
    let mut pending_flag: Option<&'static types::FlagSpec> = None;
    let mut seen_double_dash = false;

    for raw_arg in &parsed.prev_args {
        let arg = raw_arg.as_str();

        // 1. If the previous flag required a value, consume this token as that value first
        //    (so e.g. `git commit -m "--"` consumes `"--"` as the message, not end-of-options).
        if pending_flag.is_some() {
            pending_flag = None;
            continue;
        }

        // 2. End-of-options marker `--` (only when parser confirmed an unquoted `--` appeared).
        if !seen_double_dash && parsed.after_double_dash && arg == "--" {
            seen_double_dash = true;
            continue;
        }

        // 3. Flag tokens (before `--`).
        if !seen_double_dash
            && is_candidate_flag_token(arg, command, &subcommand_chain, case_insensitive_flags)
        {
            if let Some((flag_part, _inline_val)) = arg.split_once('=') {
                if let Some(found) = find_flag_in_scopes(
                    flag_part,
                    command,
                    &subcommand_chain,
                    case_insensitive_flags,
                ) {
                    record_used_flag(
                        found,
                        command,
                        &subcommand_chain,
                        allow_short_clusters,
                        &mut used_flags,
                    );
                } else if allow_short_clusters && is_short_cluster_candidate(flag_part) {
                    let _ = expand_short_cluster(
                        flag_part,
                        command,
                        &subcommand_chain,
                        &mut used_flags,
                    );
                }
                // Inline `=` already supplied the value; never set `pending_flag`.
                continue;
            }

            // Exact flag match (`-f`, `--output`, `-Syu`, `-xzvf`, `-type`, `-Path`, `/IM`, ...).
            if let Some(found) =
                find_flag_in_scopes(arg, command, &subcommand_chain, case_insensitive_flags)
            {
                record_used_flag(
                    found,
                    command,
                    &subcommand_chain,
                    allow_short_clusters,
                    &mut used_flags,
                );
                if found.takes_value() {
                    pending_flag = Some(found);
                }
                continue;
            }

            // Combined POSIX short flag cluster (e.g. `tar -xzf`, `rm -rf`, `git commit -am`).
            if allow_short_clusters
                && is_short_cluster_candidate(arg)
                && let ClusterExpansion::Expanded { pending } =
                    expand_short_cluster(arg, command, &subcommand_chain, &mut used_flags)
            {
                pending_flag = pending;
                continue;
            }

            // Unknown option starting with `-`: skip without shifting positional index.
            continue;
        }

        // 4. Subcommand resolution (only while still before positional arguments and before `--`).
        if !seen_double_dash
            && positional_index == 0
            && !active_subcommands.is_empty()
            && let Some(found_sub) = active_subcommands.iter().find(|sub| {
                names_equal(sub.name, arg, case_insensitive_subs)
                    || sub
                        .aliases
                        .iter()
                        .any(|alias| names_equal(alias, arg, case_insensitive_subs))
            })
        {
            subcommand_chain.push(found_sub);
            active_flags = found_sub.flags;
            active_args = found_sub.args;
            active_subcommands = found_sub.subcommands;
            positional_index = 0;
            continue;
        }

        // 5. Positional argument: once a non-subcommand positional appears, stop looking for subcommands.
        if !active_subcommands.is_empty() {
            active_subcommands = &[];
        }
        positional_index += 1;
    }

    // Reconcile the active token at cursor (`--flag=val`, redirection target, etc.).
    let mut flag_eq_byte_offset = None;
    match &parsed.active_kind {
        ActiveTokenKind::FlagValue {
            flag_token,
            eq_byte_offset: Some(eq_offset),
            ..
        } if !seen_double_dash => {
            if let Some(found) = find_flag_in_scopes(
                flag_token,
                command,
                &subcommand_chain,
                case_insensitive_flags,
            ) {
                if found.takes_value() {
                    pending_flag = Some(found);
                }
                flag_eq_byte_offset = Some(*eq_offset);
            } else if allow_short_clusters
                && is_short_cluster_candidate(flag_token)
                && let Some(last_ch) = flag_token.chars().last()
                && let Some(found) = find_short_char_in_scopes(last_ch, command, &subcommand_chain)
            {
                if found.takes_value() {
                    pending_flag = Some(found);
                }
                flag_eq_byte_offset = Some(*eq_offset);
            }
        }
        ActiveTokenKind::RedirTarget { .. } => {
            // Redirection targets (`>out.txt`) never fill a command flag's value.
            pending_flag = None;
        }
        _ => {}
    }

    Some(ResolvedCommandContext {
        command,
        subcommand_chain,
        active_flags,
        active_args,
        active_subcommands,
        positional_index,
        used_flags,
        pending_flag,
        flag_eq_byte_offset,
        after_double_dash: seen_double_dash || parsed.after_double_dash,
    })
}

// ---------------------------------------------------------------------------
// Internal Resolution & Formatting Helpers
// ---------------------------------------------------------------------------

#[inline]
const fn spec_is_powershell_or_cmd_only(spec: &CommandSpec) -> bool {
    !spec.platform.shell.contains(types::ShellDialect::Posix)
        && !spec.platform.shell.contains(types::ShellDialect::Fish)
}

#[inline]
const fn spec_uses_case_insensitive_flags(spec: &CommandSpec) -> bool {
    spec_is_powershell_or_cmd_only(spec)
        || (spec.platform.os.intersects(OsMask::WINDOWS)
            && !spec.platform.os.intersects(OsMask::UNIX))
}

fn is_candidate_flag_token(
    arg: &str,
    command: &CommandSpec,
    subcommand_chain: &[&types::SubcommandSpec],
    case_insensitive_flags: bool,
) -> bool {
    if arg.len() < 2 || arg == "--" {
        return false;
    }
    if arg.starts_with('-') {
        return true;
    }
    // Support Windows `/F`, `/IM`, `/S` flags and `dig +short` / `lsof +D` flags ONLY when
    // explicitly declared in the active command/subcommand spec so Unix paths like `/tmp`
    // are never misclassified as flags.
    if arg.starts_with('/') || arg.starts_with('+') {
        let probe = arg.split_once('=').map_or(arg, |(lhs, _)| lhs);
        return find_flag_in_scopes(probe, command, subcommand_chain, case_insensitive_flags)
            .is_some();
    }
    false
}

#[inline]
fn is_short_cluster_candidate(token: &str) -> bool {
    token.len() >= 3
        && token.starts_with('-')
        && !token.starts_with("--")
        && token[1..].bytes().all(|b| b.is_ascii_alphanumeric())
}

fn find_flag_in_scopes<'a>(
    token: &str,
    command: &'a CommandSpec,
    subcommand_chain: &[&'a types::SubcommandSpec],
    case_insensitive: bool,
) -> Option<&'a types::FlagSpec> {
    for sub in subcommand_chain.iter().rev() {
        if let Some(flag) = find_flag_in_slice(token, sub.flags, case_insensitive) {
            return Some(flag);
        }
    }
    find_flag_in_slice(token, command.flags, case_insensitive)
}

fn find_flag_in_slice<'a>(
    token: &str,
    flags: &'a [types::FlagSpec],
    case_insensitive: bool,
) -> Option<&'a types::FlagSpec> {
    flags.iter().find(|f| {
        f.short
            .is_some_and(|s| names_equal(s, token, case_insensitive))
            || f.long
                .is_some_and(|l| names_equal(l, token, case_insensitive))
    })
}

fn find_short_char_in_scopes<'a>(
    ch: char,
    command: &'a CommandSpec,
    subcommand_chain: &[&'a types::SubcommandSpec],
) -> Option<&'a types::FlagSpec> {
    for sub in subcommand_chain.iter().rev() {
        if let Some(flag) = sub.flags.iter().find(|f| f.matches_short_char(ch)) {
            return Some(flag);
        }
    }
    command.flags.iter().find(|f| f.matches_short_char(ch))
}

fn insert_flag_forms(flag: &types::FlagSpec, used_flags: &mut HashSet<&'static str>) {
    if let Some(short) = flag.short {
        used_flags.insert(short);
    }
    if let Some(long) = flag.long {
        used_flags.insert(long);
    }
}

fn record_used_flag(
    flag: &types::FlagSpec,
    command: &CommandSpec,
    subcommand_chain: &[&types::SubcommandSpec],
    allow_short_clusters: bool,
    used_flags: &mut HashSet<&'static str>,
) {
    insert_flag_forms(flag, used_flags);

    // If an explicit convenience combo flag like `-xzvf`, `-rf`, `-la` was entered, also mark
    // its constituent single-letter flags so they aren't suggested redundantly afterwards.
    if allow_short_clusters
        && let Some(short) = flag.short
        && is_short_cluster_candidate(short)
    {
        for ch in short[1..].chars() {
            if let Some(single) = find_short_char_in_scopes(ch, command, subcommand_chain) {
                insert_flag_forms(single, used_flags);
            }
        }
    }
}

enum ClusterExpansion<'a> {
    NotCluster,
    Expanded {
        pending: Option<&'a types::FlagSpec>,
    },
}

/// Expands a POSIX short flag cluster (e.g. `-xzf`, `-rf`, `-am`, `-n10`) into `used_flags`.
///
/// Returns [`ClusterExpansion::Expanded`] when the cluster matched at least one known
/// single-letter flag (with `pending: Some(flag)` if the FINAL flag takes a value, or `None` if
/// all flags were boolean or a non-final value-taking flag consumed the remainder of the token as
/// an attached value such as `-n10` or `-farchive.tar`).
fn expand_short_cluster<'a>(
    token: &str,
    command: &'a CommandSpec,
    subcommand_chain: &[&'a types::SubcommandSpec],
    used_flags: &mut HashSet<&'static str>,
) -> ClusterExpansion<'a> {
    let chars: Vec<char> = token[1..].chars().collect();
    if chars.is_empty() {
        return ClusterExpansion::NotCluster;
    }

    // Verify the first character corresponds to a known single-letter flag before expanding.
    let Some(first) = find_short_char_in_scopes(chars[0], command, subcommand_chain) else {
        return ClusterExpansion::NotCluster;
    };
    insert_flag_forms(first, used_flags);
    if first.takes_value() {
        // Remaining characters in token are the attached argument value (e.g. `-n10`, `-farchive.tar`).
        return ClusterExpansion::Expanded { pending: None };
    }

    let last_idx = chars.len() - 1;
    for (idx, &ch) in chars.iter().enumerate().skip(1) {
        let Some(flag) = find_short_char_in_scopes(ch, command, subcommand_chain) else {
            break;
        };
        insert_flag_forms(flag, used_flags);
        if flag.takes_value() {
            if idx == last_idx {
                return ClusterExpansion::Expanded {
                    pending: Some(flag),
                };
            }
            // Value is attached in the remaining characters of this token.
            return ClusterExpansion::Expanded { pending: None };
        }
    }

    ClusterExpansion::Expanded { pending: None }
}

fn format_flag_label(flag: &types::FlagSpec) -> String {
    match (flag.short, flag.long) {
        (Some(s), Some(l)) => format!("{s}, {l}"),
        (Some(s), None) => s.to_string(),
        (None, Some(l)) => l.to_string(),
        (None, None) => String::new(),
    }
}

fn format_arg_placeholder(arg: &ArgSpec, out: &mut String) {
    if arg.required {
        out.push('<');
        out.push_str(arg.name);
        out.push('>');
        if arg.variadic {
            out.push_str("...");
        }
    } else {
        out.push_str("[<");
        out.push_str(arg.name);
        out.push('>');
        if arg.variadic {
            out.push_str("...");
        }
        out.push(']');
    }
}

// ---------------------------------------------------------------------------
// Unit Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_command_line;
    use crate::types::{
        DynamicProviderKind, LinuxDistro, ProbeState, ShellDialect, TargetOs, ValueSource,
    };
    use std::sync::Arc;

    fn make_env(os: TargetOs, distro: LinuxDistro, shell: ShellDialect) -> SessionEnvSnapshot {
        SessionEnvSnapshot {
            os,
            distro,
            shell,
            is_local: true,
            is_remote_or_wsl: false,
            probe_state: ProbeState::Ready,
            has_probed_path: false,
            available_commands: Arc::new(HashSet::new()),
            executables: Arc::from([]),
            builtins: &[],
            env_vars: Arc::from([]),
            revision: 1,
        }
    }

    fn linux_posix() -> SessionEnvSnapshot {
        make_env(TargetOs::Linux, LinuxDistro::Debian, ShellDialect::Posix)
    }

    fn arch_posix() -> SessionEnvSnapshot {
        make_env(TargetOs::Linux, LinuxDistro::Arch, ShellDialect::Posix)
    }

    fn macos_posix() -> SessionEnvSnapshot {
        make_env(TargetOs::MacOs, LinuxDistro::Unknown, ShellDialect::Posix)
    }

    fn windows_ps() -> SessionEnvSnapshot {
        make_env(
            TargetOs::Windows,
            LinuxDistro::Unknown,
            ShellDialect::PowerShell,
        )
    }

    fn windows_cmd() -> SessionEnvSnapshot {
        make_env(TargetOs::Windows, LinuxDistro::Unknown, ShellDialect::Cmd)
    }

    #[test]
    fn platform_filtering_prevents_cross_os_and_cross_distro_leaks() {
        let debian = linux_posix();
        let ubuntu = make_env(TargetOs::Linux, LinuxDistro::Ubuntu, ShellDialect::Posix);
        let arch = arch_posix();
        let fedora = make_env(TargetOs::Linux, LinuxDistro::Fedora, ShellDialect::Posix);
        let alpine = make_env(TargetOs::Linux, LinuxDistro::Alpine, ShellDialect::Posix);
        let suse = make_env(TargetOs::Linux, LinuxDistro::OpenSuse, ShellDialect::Posix);
        let nixos = make_env(TargetOs::Linux, LinuxDistro::NixOs, ShellDialect::Posix);
        let macos = macos_posix();
        let win_ps = windows_ps();
        let win_cmd = windows_cmd();

        // `apt` visible ONLY on Debian/Ubuntu, hidden on Arch/Fedora/macOS/Windows.
        assert!(lookup_spec("apt", &debian).is_some());
        assert!(lookup_spec("apt", &ubuntu).is_some());
        assert!(lookup_spec("apt", &arch).is_none());
        assert!(lookup_spec("apt", &fedora).is_none());
        assert!(lookup_spec("apt", &macos).is_none());
        assert!(lookup_spec("apt", &win_ps).is_none());
        assert!(lookup_spec("apt", &win_cmd).is_none());
        assert!(!specs_for_env(&arch).any(|s| s.name == "apt"));
        assert!(!specs_for_env(&macos).any(|s| s.name == "apt"));
        assert!(!specs_for_env(&win_ps).any(|s| s.name == "apt"));

        // `pacman` visible on Arch, hidden on Debian/macOS/Windows.
        assert!(lookup_spec("pacman", &arch).is_some());
        assert!(lookup_spec("yay", &arch).is_some());
        assert!(lookup_spec("pacman", &debian).is_none());
        assert!(lookup_spec("pacman", &macos).is_none());
        assert!(lookup_spec("pacman", &win_ps).is_none());

        // `dnf` on Fedora, `apk` on Alpine, `zypper` on openSUSE, `nixos-rebuild` on NixOS.
        assert!(lookup_spec("dnf", &fedora).is_some());
        assert!(lookup_spec("dnf", &debian).is_none());
        assert!(lookup_spec("apk", &alpine).is_some());
        assert!(lookup_spec("apk", &arch).is_none());
        assert!(lookup_spec("zypper", &suse).is_some());
        assert!(lookup_spec("zypper", &debian).is_none());
        assert!(lookup_spec("nixos-rebuild", &nixos).is_some());
        assert!(lookup_spec("nixos-rebuild", &arch).is_none());

        // `winget` ONLY on Windows (case-insensitive + `.exe` stripped).
        assert!(lookup_spec("winget", &win_ps).is_some());
        assert!(lookup_spec("WINGET.EXE", &win_ps).is_some());
        assert!(lookup_spec("winget", &win_cmd).is_some());
        assert!(lookup_spec("winget", &debian).is_none());
        assert!(lookup_spec("winget", &macos).is_none());

        // `brew` on macOS & Linux, hidden on Windows.
        assert!(lookup_spec("brew", &macos).is_some());
        assert!(lookup_spec("brew", &debian).is_some());
        assert!(lookup_spec("brew", &win_ps).is_none());
        assert!(lookup_spec("open", &macos).is_some());
        assert!(lookup_spec("open", &debian).is_none());

        // `Set-Location` on PowerShell (case-insensitive + aliases), hidden on POSIX/CMD.
        let Some(sl_spec) = lookup_spec("set-location", &win_ps) else {
            panic!("expected Set-Location on PowerShell");
        };
        assert_eq!(sl_spec.name, "Set-Location");
        assert!(sl_spec.dirs_only());
        assert_eq!(
            lookup_spec("sl", &win_ps).map(|s| s.name),
            Some("Set-Location")
        );
        assert_eq!(
            lookup_spec("cd", &win_ps).map(|s| s.name),
            Some("Set-Location")
        );
        assert!(lookup_spec("Set-Location", &debian).is_none());
        assert!(lookup_spec("Set-Location", &win_cmd).is_none());

        // `systemctl` / `ip` / `ss` on Linux only.
        assert!(lookup_spec("systemctl", &debian).is_some());
        assert!(lookup_spec("systemctl", &macos).is_none());
        assert!(lookup_spec("systemctl", &win_ps).is_none());
        assert!(lookup_spec("ip", &arch).is_some());
        assert!(lookup_spec("ip", &macos).is_none());
    }

    #[test]
    fn boolean_flags_do_not_swallow_positional_arguments() {
        let env = linux_posix();

        // `rm -f ` -> `-f` is boolean, cursor is at positional 0 (<path>...)
        let parsed = parse_command_line("rm -f ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected rm context");
        };
        assert!(ctx.pending_flag.is_none());
        assert_eq!(ctx.positional_index, 0);
        assert!(ctx.used_flags.contains("-f"));
        assert!(ctx.used_flags.contains("--force"));
        assert!(ctx.expects_path());
        assert!(!ctx.dirs_only());
        let Some(arg) = ctx.active_arg_spec() else {
            panic!("expected positional path arg for rm -f");
        };
        assert_eq!(arg.name, "path");
        assert!(arg.variadic);

        // `mkdir -p ` -> `-p` is boolean, positional 0 (<dir>...)
        let parsed = parse_command_line("mkdir -p ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected mkdir context");
        };
        assert!(ctx.pending_flag.is_none());
        assert_eq!(ctx.positional_index, 0);
        assert!(ctx.used_flags.contains("-p"));
        assert!(ctx.expects_path());

        // `git add -p ` -> `-p` is boolean, positional 0 (GitModifiedFiles + PATH_ANY)
        let parsed = parse_command_line("git add -p ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git add context");
        };
        assert_eq!(ctx.subcommand_chain.len(), 1);
        assert_eq!(ctx.subcommand_chain[0].name, "add");
        assert!(ctx.pending_flag.is_none());
        assert_eq!(ctx.positional_index, 0);
        assert!(ctx.used_flags.contains("-p"));
        assert!(ctx.expects_path());

        // `tail -f ` -> `-f` is boolean, positional 0 (<file>...)
        let parsed = parse_command_line("tail -f ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected tail context");
        };
        assert!(ctx.pending_flag.is_none());
        assert_eq!(ctx.positional_index, 0);
        assert!(ctx.expects_path());
    }

    #[test]
    fn value_taking_flags_and_clusters_and_inline_equals_resolve_exact_arg_specs() {
        let env = linux_posix();

        // `git checkout -b ` -> pending `-b` (freeform <new-branch>)
        let parsed = parse_command_line("git checkout -b ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git checkout context");
        };
        let Some(flag) = ctx.pending_flag else {
            panic!("expected pending flag -b");
        };
        assert_eq!(flag.short, Some("-b"));
        let Some(arg) = ctx.active_arg_spec() else {
            panic!("expected active arg for -b");
        };
        assert_eq!(arg.name, "new-branch");
        assert!(arg.source.is_freeform());

        // `git checkout -b feat/x ` -> `-b` consumed `feat/x`, back to positional 0 (<branch> GitRefs)
        let parsed = parse_command_line("git checkout -b feat/x ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git checkout context after -b val");
        };
        assert!(ctx.pending_flag.is_none());
        assert_eq!(ctx.positional_index, 0);
        let Some(arg) = ctx.active_arg_spec() else {
            panic!("expected start-point branch arg");
        };
        assert_eq!(
            arg.source,
            ValueSource::Dynamic(DynamicProviderKind::GitRefs)
        );

        // `tar -xzf ` -> expands cluster `-x`, `-z`, `-f` and leaves pending `-f` (<archive>)
        let parsed = parse_command_line("tar -xzf ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected tar context");
        };
        assert!(ctx.used_flags.contains("-x"));
        assert!(ctx.used_flags.contains("-z"));
        assert!(ctx.used_flags.contains("-f"));
        let Some(tar_flag) = ctx.pending_flag else {
            panic!("expected pending flag -f from cluster -xzf");
        };
        assert_eq!(tar_flag.short, Some("-f"));
        let Some(tar_arg) = ctx.active_arg_spec() else {
            panic!("expected archive arg for tar -xzf");
        };
        assert_eq!(tar_arg.name, "archive");
        assert!(tar_arg.source.expects_path());

        // `kubectl get pods -o ` -> pending `-o`/`--output` with Enum([wide, yaml, json, ...])
        let parsed = parse_command_line("kubectl get pods -o ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected kubectl get context");
        };
        assert_eq!(ctx.positional_index, 1);
        assert!(ctx.flag_eq_byte_offset.is_none());
        let Some(o_flag) = ctx.pending_flag else {
            panic!("expected pending flag -o");
        };
        assert_eq!(o_flag.long, Some("--output"));
        let Some(o_arg) = ctx.active_arg_spec() else {
            panic!("expected output format arg");
        };
        match o_arg.source {
            ValueSource::Enum(vals) => {
                assert!(vals.iter().any(|v| v.value == "yaml"));
                assert!(vals.iter().any(|v| v.value == "json"));
                assert!(vals.iter().any(|v| v.value == "wide"));
            }
            other => panic!("expected Enum for kubectl -o, got {other:?}"),
        }

        // `kubectl get pods --output=ya` -> inline `=` pending `--output` with exact byte offset
        let line = "kubectl get pods --output=ya";
        let parsed = parse_command_line(line, ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected kubectl inline flag context");
        };
        assert_eq!(ctx.flag_eq_byte_offset, line.find('='));
        let Some(inline_flag) = ctx.pending_flag else {
            panic!("expected pending flag --output for inline =");
        };
        assert_eq!(inline_flag.long, Some("--output"));
        assert!(matches!(
            ctx.active_arg_spec().map(|a| a.source),
            Some(ValueSource::Enum(_))
        ));

        // `git commit -m ` -> pending `-m` (freeform <message>)
        let parsed = parse_command_line("git commit -m ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git commit context");
        };
        let Some(m_flag) = ctx.pending_flag else {
            panic!("expected pending flag -m");
        };
        assert_eq!(m_flag.long, Some("--message"));
        assert!(
            ctx.active_arg_spec()
                .is_some_and(|a| a.source.is_freeform())
        );
    }

    #[test]
    fn double_dash_stops_flag_parsing_and_preserves_positional_args() {
        let env = linux_posix();
        let parsed = parse_command_line("git checkout -- -weird-file", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git checkout -- context");
        };
        assert!(ctx.after_double_dash);
        assert!(ctx.pending_flag.is_none());
        assert_eq!(ctx.positional_index, 0);
        assert!(ctx.used_flags.is_empty());

        // After `--`, a preceding `-weird-file` is positional, NOT a flag.
        let parsed2 = parse_command_line("git checkout -- -weird-file ", ShellDialect::Posix);
        let Some(ctx2) = resolve_command_context(&parsed2, &env) else {
            panic!("expected git checkout -- positional context");
        };
        assert!(ctx2.after_double_dash);
        assert!(ctx2.pending_flag.is_none());
        assert_eq!(ctx2.positional_index, 1);
        let Some(arg2) = ctx2.active_arg_spec() else {
            panic!("expected variadic path arg at positional index 1");
        };
        assert_eq!(arg2.name, "path");
        assert!(arg2.source.expects_path());
    }

    #[test]
    fn signature_and_active_param_hint_generation() {
        let env = linux_posix();

        // Positional arg signature (`git push origin `)
        let parsed = parse_command_line("git push origin ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git push context");
        };
        let sig = ctx.build_signature(Some("~/repo".to_string()));
        assert_eq!(sig.command_path, "git push");
        assert!(sig.syntax.contains("git push [flags]"));
        assert!(sig.syntax.contains("[<remote>]"));
        assert!(sig.syntax.contains("[<branch>...]"));
        assert_eq!(sig.context_label.as_deref(), Some("~/repo"));
        let Some(param) = sig.active_param else {
            panic!("expected active positional param hint");
        };
        assert_eq!(param.name, "branch");
        assert!(param.flag_label.is_none());

        // Value-taking flag signature (`git commit -m `)
        let parsed_flag = parse_command_line("git commit -m ", ShellDialect::Posix);
        let Some(ctx_flag) = resolve_command_context(&parsed_flag, &env) else {
            panic!("expected git commit -m context");
        };
        let sig_flag = ctx_flag.build_signature(None);
        assert_eq!(sig_flag.command_path, "git commit");
        let Some(flag_param) = sig_flag.active_param else {
            panic!("expected active flag param hint");
        };
        assert_eq!(flag_param.name, "message");
        assert_eq!(flag_param.flag_label.as_deref(), Some("-m, --message"));
        assert!(flag_param.required);
    }

    #[test]
    fn conflict_and_repeat_flag_exclusion_rules() {
        let env = linux_posix();

        // `--soft` excludes `--hard`, `--mixed`, and itself (`--soft`) on `git reset`.
        let parsed = parse_command_line("git reset --soft ", ShellDialect::Posix);
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected git reset context");
        };
        let Some(soft) = ctx.find_flag("--soft") else {
            panic!("missing --soft");
        };
        let Some(hard) = ctx.find_flag("--hard") else {
            panic!("missing --hard");
        };
        let Some(mixed) = ctx.find_flag("--mixed") else {
            panic!("missing --mixed");
        };
        let Some(patch) = ctx.find_flag("--patch") else {
            panic!("missing --patch");
        };
        assert!(ctx.is_flag_excluded(soft));
        assert!(ctx.is_flag_excluded(hard));
        assert!(ctx.is_flag_excluded(mixed));
        assert!(!ctx.is_flag_excluded(patch));

        // Non-repeatable `-m` on `git commit` excluded after use.
        let parsed_commit = parse_command_line("git commit -m 'init' ", ShellDialect::Posix);
        let Some(ctx_commit) = resolve_command_context(&parsed_commit, &env) else {
            panic!("expected git commit context");
        };
        let Some(msg_flag) = ctx_commit.find_flag("-m") else {
            panic!("missing -m");
        };
        assert!(ctx_commit.is_flag_excluded(msg_flag));

        // Repeatable `-H` on `curl` still allowed after use.
        let parsed_curl =
            parse_command_line("curl -H 'Accept: application/json' ", ShellDialect::Posix);
        let Some(ctx_curl) = resolve_command_context(&parsed_curl, &env) else {
            panic!("expected curl context");
        };
        let Some(header_flag) = ctx_curl.find_flag("-H") else {
            panic!("missing -H on curl");
        };
        assert!(header_flag.repeatable);
        assert!(!ctx_curl.is_flag_excluded(header_flag));
    }

    #[test]
    fn global_flags_before_nested_subcommands_resolve_cleanly() {
        let env = linux_posix();

        // `docker compose -f compose.prod.yml up ` -> nested subcommand `up` + DockerComposeServices
        let parsed = parse_command_line(
            "docker compose -f compose.prod.yml up ",
            ShellDialect::Posix,
        );
        let Some(ctx) = resolve_command_context(&parsed, &env) else {
            panic!("expected docker compose up context");
        };
        let names: Vec<&str> = ctx.subcommand_chain.iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["compose", "up"]);
        assert_eq!(ctx.positional_index, 0);
        assert_eq!(
            ctx.active_arg_spec().map(|a| a.source),
            Some(ValueSource::Dynamic(
                DynamicProviderKind::DockerComposeServices
            ))
        );

        // `kubectl -n prod get pods ` -> `-n prod` skipped before `get`
        let parsed_k = parse_command_line("kubectl -n prod get pods ", ShellDialect::Posix);
        let Some(ctx_k) = resolve_command_context(&parsed_k, &env) else {
            panic!("expected kubectl -n prod get context");
        };
        assert_eq!(ctx_k.subcommand_chain.len(), 1);
        assert_eq!(ctx_k.subcommand_chain[0].name, "get");
        assert_eq!(ctx_k.positional_index, 1);
        assert!(ctx_k.used_flags.contains("-n"));
        let Some(all_ns) = ctx_k.find_flag("-A") else {
            panic!("missing -A on kubectl get");
        };
        assert!(ctx_k.is_flag_excluded(all_ns));
    }

    #[test]
    fn powershell_and_cmd_flags_and_short_attached_values_resolve_accurately() {
        // PowerShell case-insensitive parameter matching (`Set-Location -path `)
        let ps_env = windows_ps();
        let parsed_ps = parse_command_line("set-location -path ", ShellDialect::PowerShell);
        let Some(ctx_ps) = resolve_command_context(&parsed_ps, &ps_env) else {
            panic!("expected Set-Location context");
        };
        assert_eq!(ctx_ps.command.name, "Set-Location");
        let Some(path_flag) = ctx_ps.pending_flag else {
            panic!("expected pending -Path flag");
        };
        assert_eq!(path_flag.short, Some("-Path"));
        assert!(ctx_ps.dirs_only());

        // Windows CMD slash flags (`taskkill /F /IM `)
        let cmd_env = windows_cmd();
        let parsed_cmd = parse_command_line("taskkill /F /IM ", ShellDialect::Cmd);
        let Some(ctx_cmd) = resolve_command_context(&parsed_cmd, &cmd_env) else {
            panic!("expected taskkill context");
        };
        assert!(ctx_cmd.used_flags.contains("/F"));
        let Some(im_flag) = ctx_cmd.pending_flag else {
            panic!("expected pending /IM flag");
        };
        assert_eq!(im_flag.short, Some("/IM"));
        assert_eq!(
            ctx_cmd.active_arg_spec().map(|a| a.name),
            Some("image-name")
        );

        // Attached short flag value (`head -n20 ` does NOT leave `-n` pending)
        let linux_env = linux_posix();
        let parsed_head = parse_command_line("head -n20 ", ShellDialect::Posix);
        let Some(ctx_head) = resolve_command_context(&parsed_head, &linux_env) else {
            panic!("expected head context");
        };
        assert!(ctx_head.used_flags.contains("-n"));
        assert!(ctx_head.pending_flag.is_none());
        assert_eq!(ctx_head.positional_index, 0);
        assert!(ctx_head.expects_path());
    }
}
