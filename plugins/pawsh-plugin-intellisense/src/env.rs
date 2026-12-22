//! Environment and system capability awareness for local and remote terminal sessions.
//!
//! Discovers OS, Linux distribution (`/etc/os-release`), active shell dialect, built-in commands,
//! `$PATH` executables, and redacted environment variables asynchronously without blocking the UI.
//! Strictly isolates remote SSH / WSL / container sessions from local host capabilities so tools
//! like `apt`, `pacman`, `brew`, or `winget` never leak onto incompatible environments.

use crate::types::{
    EnvVarEntry, LinuxDistro, PathExecutable, PlatformFilter, ProbeState, SessionEnvSnapshot,
    ShellDialect, TargetOs, strip_windows_exec_ext,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::SessionId;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// Upper bound on unique executables indexed from `$PATH` (local or remote).
pub const MAX_PATH_EXECUTABLES: usize = 4_096;
/// TTL before refreshing the local `$PATH` and environment snapshot.
pub const LOCAL_PROBE_TTL: Duration = Duration::from_secs(60);
/// TTL before re-probing a connected remote SSH session.
pub const REMOTE_PROBE_TTL: Duration = Duration::from_secs(120);
/// Cooldown after a failed remote probe on the same connection epoch.
const REMOTE_PROBE_ERROR_BACKOFF: Duration = Duration::from_secs(15);
/// Maximum preview length shown for non-sensitive environment variables.
const MAX_ENV_PREVIEW_CHARS: usize = 64;

/// Built-in commands for POSIX shells (`bash`, `zsh`, `sh`, `dash`, `ksh`).
pub const POSIX_BUILTINS: &[&str] = &[
    "cd", "pushd", "popd", "dirs", "pwd", "echo", "printf", "export", "unset", "local", "readonly",
    "declare", "typeset", "alias", "unalias", "source", ".", "eval", "exec", "command", "builtin",
    "type", "hash", "history", "jobs", "fg", "bg", "wait", "disown", "kill", "set", "shopt",
    "setopt", "unsetopt", "umask", "ulimit", "read", "trap", "test", "[", "true", "false", "exit",
    "return", "break", "continue", "shift", "times", "help", "fc", "bind", "complete", "compgen",
    "autoload", "whence", "zstyle",
];

/// Built-in commands for Fish shell.
pub const FISH_BUILTINS: &[&str] = &[
    "cd",
    "pushd",
    "popd",
    "prevd",
    "nextd",
    "dirh",
    "pwd",
    "echo",
    "printf",
    "set",
    "set_color",
    "functions",
    "function",
    "abbr",
    "alias",
    "source",
    ".",
    "eval",
    "exec",
    "command",
    "builtin",
    "type",
    "status",
    "string",
    "math",
    "contains",
    "count",
    "jobs",
    "fg",
    "bg",
    "wait",
    "disown",
    "history",
    "read",
    "test",
    "[",
    "true",
    "false",
    "exit",
    "return",
    "break",
    "continue",
    "random",
    "ulimit",
    "umask",
    "complete",
    "bind",
    "emit",
    "argparse",
    "path",
];

/// Built-in commands, core cmdlets, and standard aliases for PowerShell (`pwsh` / `powershell`).
pub const POWERSHELL_BUILTINS: &[&str] = &[
    "cd",
    "sl",
    "chdir",
    "Set-Location",
    "Push-Location",
    "Pop-Location",
    "pushd",
    "popd",
    "pwd",
    "Get-Location",
    "gl",
    "ls",
    "dir",
    "gci",
    "Get-ChildItem",
    "cat",
    "gc",
    "type",
    "Get-Content",
    "echo",
    "Write-Output",
    "Write-Host",
    "cls",
    "clear",
    "Clear-Host",
    "cp",
    "copy",
    "cpi",
    "Copy-Item",
    "mv",
    "move",
    "mi",
    "Move-Item",
    "rm",
    "del",
    "erase",
    "rd",
    "ri",
    "rmdir",
    "Remove-Item",
    "mkdir",
    "md",
    "ni",
    "New-Item",
    "Test-Path",
    "Resolve-Path",
    "Join-Path",
    "Split-Path",
    "Select-String",
    "sls",
    "Select-Object",
    "select",
    "Where-Object",
    "where",
    "?",
    "ForEach-Object",
    "foreach",
    "%",
    "Sort-Object",
    "sort",
    "Group-Object",
    "Measure-Object",
    "Format-Table",
    "ft",
    "Format-List",
    "fl",
    "Out-File",
    "Out-String",
    "Out-Null",
    "Tee-Object",
    "tee",
    "Get-Process",
    "ps",
    "gps",
    "Stop-Process",
    "kill",
    "spps",
    "Get-Service",
    "gsv",
    "Start-Service",
    "Stop-Service",
    "Restart-Service",
    "Get-Command",
    "gcm",
    "Get-Help",
    "help",
    "man",
    "Get-Alias",
    "gal",
    "Set-Alias",
    "sal",
    "Get-History",
    "h",
    "history",
    "Invoke-Expression",
    "iex",
    "Invoke-WebRequest",
    "iwr",
    "curl",
    "wget",
    "Invoke-RestMethod",
    "irm",
    "Set-Variable",
    "Get-Variable",
    "Remove-Variable",
    "Clear-Variable",
    "Start-Process",
    "saps",
    "start",
    "exit",
    "return",
];

/// Built-in commands for Windows Command Prompt (`cmd.exe`).
pub const CMD_BUILTINS: &[&str] = &[
    "cd", "chdir", "dir", "cls", "copy", "xcopy", "robocopy", "move", "del", "erase", "rd",
    "rmdir", "md", "mkdir", "ren", "rename", "type", "echo", "set", "setx", "path", "pushd",
    "popd", "assoc", "ftype", "call", "cmd", "color", "date", "time", "exit", "find", "findstr",
    "for", "goto", "if", "mklink", "more", "pause", "prompt", "rem", "start", "title", "tree",
    "ver", "vol", "where",
];

/// Returns the static built-in command slice for `dialect`.
#[inline]
pub const fn builtins_for_dialect(dialect: ShellDialect) -> &'static [&'static str] {
    match dialect {
        ShellDialect::Posix => POSIX_BUILTINS,
        ShellDialect::Fish => FISH_BUILTINS,
        ShellDialect::PowerShell => POWERSHELL_BUILTINS,
        ShellDialect::Cmd => CMD_BUILTINS,
    }
}

/// Detects the local host Linux distro once synchronously from `/etc/os-release`.
pub fn detect_local_distro() -> LinuxDistro {
    static LOCAL_DISTRO: OnceLock<LinuxDistro> = OnceLock::new();
    *LOCAL_DISTRO.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            if let Ok(text) = std::fs::read_to_string("/etc/os-release")
                .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
            {
                return LinuxDistro::parse_os_release_text(&text);
            }
        }
        LinuxDistro::Unknown
    })
}

fn detect_default_local_shell(os: TargetOs) -> ShellDialect {
    if os.is_unix()
        && let Ok(shell_env) = std::env::var("SHELL")
        && !shell_env.trim().is_empty()
    {
        return ShellDialect::from_shell_program(Some(&shell_env), os);
    }
    ShellDialect::from_shell_program(None, os)
}

/// Returns `true` if an environment variable name is potentially secret/sensitive and must NOT
/// have its value previewed in the completion popup.
pub fn is_sensitive_env_var(name: &str) -> bool {
    const SENSITIVE_SUBSTRINGS: &[&str] = &[
        "TOKEN",
        "SECRET",
        "KEY",
        "PASS",
        "PWD",
        "CREDENTIAL",
        "AUTH",
        "PRIVATE",
        "COOKIE",
        "SESSION",
    ];
    let upper = name.to_ascii_uppercase();
    // Standard POSIX working-directory variables (`PWD`, `OLDPWD`) are safe directory paths.
    if upper == "PWD" || upper == "OLDPWD" {
        return false;
    }
    SENSITIVE_SUBSTRINGS.iter().any(|pat| upper.contains(pat))
}

/// Formats a safe, truncated preview string for an environment variable (returns `None` for
/// sensitive names or empty values).
pub fn format_env_preview(name: &str, value: &str) -> Option<Arc<str>> {
    if is_sensitive_env_var(name) {
        return None;
    }
    let cleaned = value.trim();
    if cleaned.is_empty() {
        return None;
    }
    let single_line: String = cleaned
        .chars()
        .take(MAX_ENV_PREVIEW_CHARS + 1)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if single_line.chars().count() > MAX_ENV_PREVIEW_CHARS {
        let mut truncated: String = single_line.chars().take(MAX_ENV_PREVIEW_CHARS).collect();
        truncated.push('…');
        Some(Arc::from(truncated.as_str()))
    } else {
        Some(Arc::from(single_line.as_str()))
    }
}

// ---------------------------------------------------------------------------
// Command-to-Environment Compatibility Filtering
// ---------------------------------------------------------------------------

/// Maps known OS/distro-specific commands to their required [`PlatformFilter`].
pub fn command_platform_filter(cmd_name: &str) -> Option<PlatformFilter> {
    let base = cmd_name.rsplit(['/', '\\']).next().unwrap_or(cmd_name);
    let norm = strip_windows_exec_ext(base).to_ascii_lowercase();
    match norm.as_str() {
        // Debian / Ubuntu family
        "apt" | "apt-get" | "apt-cache" | "aptitude" | "dpkg" | "dpkg-query" | "dpkg-deb"
        | "add-apt-repository" | "nala" => Some(PlatformFilter::DEBIAN_FAMILY),

        // Arch Linux family
        "pacman" | "yay" | "paru" | "makepkg" | "pactree" | "pacstrap" | "arch-chroot"
        | "paccache" | "reflector" => Some(PlatformFilter::ARCH_FAMILY),

        // Fedora / RHEL family
        "dnf" | "dnf5" | "yum" | "rpm" => Some(PlatformFilter::RPM_FAMILY),

        // Alpine Linux
        "apk" => Some(PlatformFilter::ALPINE),

        // openSUSE / SLES
        "zypper" => Some(PlatformFilter::SUSE),

        // NixOS-only management commands
        "nixos-rebuild" | "nixos-option" => Some(PlatformFilter::NIXOS),

        // Cross-Unix tools (Linux & macOS, never native Windows)
        "nix" | "brew" => Some(PlatformFilter::LINUX_OR_MACOS),

        // Gentoo
        "emerge" | "equery" | "eselect" => Some(PlatformFilter::GENTOO),

        // Linux-only system/network/service tools
        "systemctl" | "journalctl" | "hostnamectl" | "timedatectl" | "loginctl" | "ss" | "ip"
        | "lsblk" | "lsusb" | "lspci" | "free" | "dmesg" | "modprobe" | "ufw" | "firewall-cmd"
        | "nmcli" => Some(PlatformFilter::LINUX),

        // macOS-only tools
        "open" | "pbcopy" | "pbpaste" | "launchctl" | "defaults" | "xcode-select" | "mdfind"
        | "mdls" | "osascript" | "caffeinate" | "say" | "networksetup" | "diskutil"
        | "softwareupdate" | "sw_vers" | "pmset" | "scutil" => Some(PlatformFilter::MACOS),

        // Windows-only tools
        "winget" | "choco" | "scoop" | "wsl" | "cmd" | "powershell" | "netsh" | "tasklist"
        | "taskkill" | "icacls" | "reg" | "robocopy" | "xcopy" | "attrib" | "wmic" | "diskpart"
        | "bcdedit" | "sfc" | "dism" | "setx" | "clip" | "explorer" => {
            Some(PlatformFilter::WINDOWS)
        }

        _ => None,
    }
}

/// Returns `true` when `cmd` is compatible with `env`'s OS, distro, shell, and probed `$PATH`.
///
/// - Always allows active shell builtins (`cd`, `export`, `Set-Location`, etc.).
/// - Rejects platform/distro-mismatched tools (`apt` on Arch/macOS/Windows, `pacman` on
///   Debian/macOS/Windows, `winget` on Linux/macOS, `brew` on Windows, `systemctl` on
///   macOS/Windows) even before `$PATH` scanning completes.
/// - When `env.has_probed_path` is `true`, verifies the command exists on `$PATH`.
pub fn is_command_compatible_with_env(cmd: &str, env: &SessionEnvSnapshot) -> bool {
    let trimmed = cmd.trim();
    if trimmed.is_empty() {
        return false;
    }

    // Explicit path invocation (`./bin`, `/usr/bin/foo`, `C:\tools\app.exe`).
    if has_windows_drive_prefix(trimmed) {
        return env.os == TargetOs::Windows;
    }
    if trimmed.starts_with('/') {
        return env.os != TargetOs::Windows || !env.shell.is_windows_shell();
    }
    if trimmed.starts_with("./")
        || trimmed.starts_with("../")
        || trimmed.starts_with(".\\")
        || trimmed.starts_with("..\\")
        || trimmed.starts_with("~/")
        || trimmed.starts_with("~\\")
    {
        return true;
    }

    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let norm = strip_windows_exec_ext(base);
    if norm.is_empty() {
        return false;
    }

    // Active shell builtins are always runnable in that shell.
    if env.is_builtin(norm) {
        return true;
    }

    // PowerShell Verb-Noun cmdlets (`Get-ChildItem`, `Set-Location`, `Invoke-RestMethod`, ...)
    // are only compatible in PowerShell sessions.
    if looks_like_powershell_cmdlet(norm) && env.shell != ShellDialect::PowerShell {
        return false;
    }

    // Hard OS / distro / shell gate for platform-specific utilities & package managers.
    if let Some(filter) = command_platform_filter(norm)
        && !filter.matches(env.os, env.distro, env.shell)
    {
        return false;
    }

    // When `$PATH` has been probed for this session, verify the command is actually installed.
    if env.has_probed_path {
        return env.is_command_available(norm);
    }

    true
}

#[inline]
fn has_windows_drive_prefix(token: &str) -> bool {
    let bytes = token.as_bytes();
    bytes.len() >= 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
}

/// Heuristic identifying PowerShell `Verb-Noun` cmdlet names (e.g. `Get-ChildItem`, `Invoke-WebRequest`).
pub fn looks_like_powershell_cmdlet(name: &str) -> bool {
    let Some((verb, noun)) = name.split_once('-') else {
        return false;
    };
    if noun.is_empty() || !noun.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return false;
    }
    matches!(
        verb.to_ascii_lowercase().as_str(),
        "get"
            | "set"
            | "new"
            | "remove"
            | "add"
            | "clear"
            | "copy"
            | "move"
            | "rename"
            | "invoke"
            | "select"
            | "where"
            | "foreach"
            | "format"
            | "out"
            | "write"
            | "read"
            | "start"
            | "stop"
            | "restart"
            | "test"
            | "resolve"
            | "join"
            | "split"
            | "push"
            | "pop"
            | "measure"
            | "group"
            | "sort"
            | "export"
            | "import"
            | "convertto"
            | "convertfrom"
            | "enable"
            | "disable"
            | "update"
            | "install"
            | "uninstall"
            | "register"
            | "unregister"
    )
}

// ---------------------------------------------------------------------------
// Remote SSH Probe Output Parser
// ---------------------------------------------------------------------------

/// Parses the structured stdout from the read-only one-shot remote environment probe:
/// ```text
/// <uname -s>
/// <optional /etc/os-release lines>
/// __PAWSH_SHELL__=/bin/zsh
/// __PAWSH_HOME__=/home/ops
/// __PAWSH_PATH__=/usr/local/bin:/usr/bin:/bin
/// __PAWSH_BINS__
/// git
/// pacman
/// ...
/// ```
pub fn parse_remote_env_probe_output(stdout: &str, existing_rev: u64) -> SessionEnvSnapshot {
    let mut os = TargetOs::Unknown;
    let mut os_release_buf = String::new();
    let mut shell_prog: Option<String> = None;
    let mut home_val: Option<String> = None;
    let mut path_val: Option<String> = None;
    let mut in_bins = false;
    let mut saw_bins_marker = false;
    let mut raw_bins: Vec<String> = Vec::new();

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        if in_bins {
            if line.is_empty()
                || line.contains('/')
                || line.contains(char::is_whitespace)
                || line.starts_with("ls:")
            {
                continue;
            }
            if raw_bins.len() < MAX_PATH_EXECUTABLES {
                raw_bins.push(line.to_string());
            }
            continue;
        }

        if line == "__PAWSH_BINS__" {
            in_bins = true;
            saw_bins_marker = true;
            continue;
        }
        if let Some(val) = line.strip_prefix("__PAWSH_SHELL__=") {
            let v = val.trim();
            if !v.is_empty() {
                shell_prog = Some(v.to_string());
            }
            continue;
        }
        if let Some(val) = line.strip_prefix("__PAWSH_HOME__=") {
            let v = val.trim();
            if !v.is_empty() {
                home_val = Some(v.to_string());
            }
            continue;
        }
        if let Some(val) = line.strip_prefix("__PAWSH_PATH__=") {
            let v = val.trim();
            if !v.is_empty() {
                path_val = Some(v.to_string());
            }
            continue;
        }

        if line.is_empty() {
            continue;
        }

        // First non-key/value line is `uname -s`.
        if os == TargetOs::Unknown && !line.contains('=') {
            let parsed_os = TargetOs::from_uname(line);
            if parsed_os != TargetOs::Unknown {
                os = parsed_os;
                continue;
            }
        }

        if line.contains('=') {
            os_release_buf.push_str(line);
            os_release_buf.push('\n');
        }
    }

    let distro = if os == TargetOs::Linux && !os_release_buf.is_empty() {
        LinuxDistro::parse_os_release_text(&os_release_buf)
    } else {
        LinuxDistro::Unknown
    };

    let shell = ShellDialect::from_shell_program(shell_prog.as_deref(), os);
    let case_insensitive = os.is_case_insensitive_commands();

    let mut available_commands = HashSet::with_capacity(raw_bins.len().min(MAX_PATH_EXECUTABLES));
    let mut executables = Vec::with_capacity(raw_bins.len().min(MAX_PATH_EXECUTABLES));
    for bin in raw_bins {
        let canonical = if case_insensitive {
            strip_windows_exec_ext(&bin).to_string()
        } else {
            bin
        };
        if canonical.is_empty() {
            continue;
        }
        let key = if case_insensitive {
            canonical.to_ascii_lowercase()
        } else {
            canonical.clone()
        };
        if available_commands.insert(key) {
            executables.push(PathExecutable {
                name: Arc::from(canonical.as_str()),
                full_path: None,
            });
        }
    }
    executables.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut env_vars = Vec::new();
    if let Some(ref h) = home_val {
        env_vars.push(EnvVarEntry {
            name: Arc::from("HOME"),
            preview: format_env_preview("HOME", h),
        });
    }
    if let Some(ref p) = path_val {
        env_vars.push(EnvVarEntry {
            name: Arc::from("PATH"),
            preview: format_env_preview("PATH", p),
        });
    }
    if let Some(ref s) = shell_prog {
        env_vars.push(EnvVarEntry {
            name: Arc::from("SHELL"),
            preview: format_env_preview("SHELL", s),
        });
    }

    let has_probed_path = saw_bins_marker && !available_commands.is_empty();
    let probe_state = if os != TargetOs::Unknown || has_probed_path {
        ProbeState::Ready
    } else {
        ProbeState::Fallback
    };

    SessionEnvSnapshot {
        os,
        distro,
        shell,
        is_local: false,
        is_remote_or_wsl: true,
        probe_state,
        has_probed_path,
        available_commands: Arc::new(available_commands),
        executables: Arc::from(executables),
        builtins: builtins_for_dialect(shell),
        env_vars: Arc::from(env_vars),
        revision: existing_rev.wrapping_add(1),
    }
}

// ---------------------------------------------------------------------------
// Local PATH & Environment Scanner
// ---------------------------------------------------------------------------

struct LocalProbeData {
    available_commands: Arc<HashSet<String>>,
    executables: Arc<[PathExecutable]>,
    env_vars: Arc<[EnvVarEntry]>,
    probed_at: Option<Instant>,
    probe_state: ProbeState,
    has_probed_path: bool,
    revision: u64,
}

fn scan_local_path_and_env(
    os: TargetOs,
) -> (HashSet<String>, Vec<PathExecutable>, Vec<EnvVarEntry>) {
    let mut available_commands = HashSet::with_capacity(512);
    let mut executables = Vec::with_capacity(512);

    if let Some(path_os) = std::env::var_os("PATH") {
        let mut seen_dirs: HashSet<PathBuf> = HashSet::new();
        let pathext = windows_pathext_list();
        let case_insensitive = os.is_case_insensitive_commands();

        'dirs: for dir in std::env::split_paths(&path_os) {
            if dir.as_os_str().is_empty() || !seen_dirs.insert(dir.clone()) {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                if executables.len() >= MAX_PATH_EXECUTABLES {
                    break 'dirs;
                }
                let raw_name = entry.file_name().to_string_lossy().into_owned();
                if raw_name.is_empty() || raw_name.starts_with('.') {
                    continue;
                }
                let path = entry.path();
                if !is_executable_entry(&entry, &path, &raw_name, &pathext) {
                    continue;
                }
                let canonical = if case_insensitive {
                    strip_windows_exec_ext(&raw_name).to_string()
                } else {
                    raw_name
                };
                if canonical.is_empty() {
                    continue;
                }
                let key = if case_insensitive {
                    canonical.to_ascii_lowercase()
                } else {
                    canonical.clone()
                };
                if available_commands.insert(key) {
                    let full_str = path.to_string_lossy();
                    executables.push(PathExecutable {
                        name: Arc::from(canonical.as_str()),
                        full_path: Some(Arc::from(full_str.as_ref())),
                    });
                }
            }
        }
    }

    executables.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });

    let mut env_vars: Vec<EnvVarEntry> = std::env::vars_os()
        .filter_map(|(k, v)| {
            let name = k.to_string_lossy().into_owned();
            if name.is_empty() {
                return None;
            }
            let val = v.to_string_lossy();
            let preview = format_env_preview(&name, &val);
            Some(EnvVarEntry {
                name: Arc::from(name.as_str()),
                preview,
            })
        })
        .collect();
    env_vars.sort_by(|a, b| {
        a.name
            .to_ascii_lowercase()
            .cmp(&b.name.to_ascii_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    });

    (available_commands, executables, env_vars)
}

fn windows_pathext_list() -> Vec<String> {
    #[cfg(windows)]
    {
        if let Ok(raw) = std::env::var("PATHEXT") {
            let exts: Vec<String> = raw
                .split(';')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.starts_with('.') && s.len() > 1)
                .collect();
            if !exts.is_empty() {
                return exts;
            }
        }
        vec![
            ".com".to_string(),
            ".exe".to_string(),
            ".bat".to_string(),
            ".cmd".to_string(),
            ".ps1".to_string(),
        ]
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[allow(
    unused_variables,
    reason = "platform-specific cfg branches use different subsets of entry, path, file_name, and pathext"
)]
fn is_executable_entry(
    entry: &std::fs::DirEntry,
    path: &Path,
    file_name: &str,
    pathext: &[String],
) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Ok(ft) = entry.file_type() else {
            return false;
        };
        if ft.is_dir() {
            return false;
        }
        let meta = if ft.is_symlink() {
            std::fs::metadata(path).ok()
        } else {
            entry.metadata().ok()
        };
        meta.is_some_and(|m| m.is_file() && (m.permissions().mode() & 0o111) != 0)
    }
    #[cfg(windows)]
    {
        let Ok(ft) = entry.file_type() else {
            return false;
        };
        if ft.is_dir() {
            return false;
        }
        let lower = file_name.to_ascii_lowercase();
        pathext.iter().any(|ext| lower.ends_with(ext))
    }
    #[cfg(not(any(unix, windows)))]
    {
        entry.file_type().is_ok_and(|ft| ft.is_file())
    }
}

// ---------------------------------------------------------------------------
// Session Environment Registry
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct CachedRemoteEnv {
    epoch: u64,
    fetched_at: Instant,
    snapshot: Arc<SessionEnvSnapshot>,
}

/// Thread-safe capability registry managing the local host environment and isolated per-session
/// remote SSH / WSL / container environments.
pub struct SessionEnvRegistry {
    local_os: TargetOs,
    local_distro: LinuxDistro,
    default_local_shell: ShellDialect,
    local_data: Arc<RwLock<LocalProbeData>>,
    local_probing: Arc<AtomicBool>,
    remote_sessions: RwLock<HashMap<SessionId, CachedRemoteEnv>>,
    remote_in_flight: Mutex<HashMap<SessionId, u64>>,
    remote_backoff: Mutex<HashMap<SessionId, (u64, Instant)>>,
    revision: Arc<AtomicU64>,
}

impl Default for SessionEnvRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for SessionEnvRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionEnvRegistry")
            .field("local_os", &self.local_os)
            .field("local_distro", &self.local_distro)
            .field("revision", &self.revision())
            .finish_non_exhaustive()
    }
}

impl SessionEnvRegistry {
    /// Creates a new registry initialized synchronously with local OS and `/etc/os-release`
    /// distro detection (zero `$PATH` I/O on construction).
    pub fn new() -> Self {
        let local_os = TargetOs::current();
        let local_distro = detect_local_distro();
        let default_local_shell = detect_default_local_shell(local_os);
        Self::with_local_identity(local_os, local_distro, default_local_shell)
    }

    /// Creates a registry with explicit local OS/distro/shell (ideal for deterministic unit tests).
    pub fn with_local_identity(
        local_os: TargetOs,
        local_distro: LinuxDistro,
        default_local_shell: ShellDialect,
    ) -> Self {
        Self {
            local_os,
            local_distro,
            default_local_shell,
            local_data: Arc::new(RwLock::new(LocalProbeData {
                available_commands: Arc::new(HashSet::new()),
                executables: Arc::from([]),
                env_vars: Arc::from([]),
                probed_at: None,
                probe_state: ProbeState::Unprobed,
                has_probed_path: false,
                revision: 0,
            })),
            local_probing: Arc::new(AtomicBool::new(false)),
            remote_sessions: RwLock::new(HashMap::new()),
            remote_in_flight: Mutex::new(HashMap::new()),
            remote_backoff: Mutex::new(HashMap::new()),
            revision: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Monotonic revision bumped whenever local or remote capability snapshots update.
    #[inline]
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    /// Returns `true` when the local `$PATH` cache is missing or past `LOCAL_PROBE_TTL`.
    pub fn local_needs_probe(&self) -> bool {
        let guard = self.local_data.read();
        guard
            .probed_at
            .is_none_or(|t| t.elapsed() >= LOCAL_PROBE_TTL)
    }

    /// Runs a synchronous local `$PATH` and environment scan, updating the cache immediately.
    pub fn probe_local_sync(&self) {
        let (avail, execs, vars) = scan_local_path_and_env(self.local_os);
        let now = Instant::now();
        let next_rev = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        let mut guard = self.local_data.write();
        guard.has_probed_path = !avail.is_empty();
        guard.available_commands = Arc::new(avail);
        guard.executables = Arc::from(execs);
        guard.env_vars = Arc::from(vars);
        guard.probed_at = Some(now);
        guard.probe_state = ProbeState::Ready;
        guard.revision = next_rev;
    }

    /// Coalesced background probe of local `$PATH` and environment variables (60s TTL).
    ///
    /// Runs at most one probe at a time and notifies `notify` upon completion so UI popups refresh.
    pub fn ensure_local_probed_async(
        &self,
        runtime: Option<&tokio::runtime::Handle>,
        notify: Option<Arc<tokio::sync::Notify>>,
    ) {
        if !self.local_needs_probe() {
            return;
        }
        if self
            .local_probing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        {
            let mut guard = self.local_data.write();
            if guard.probe_state == ProbeState::Unprobed {
                guard.probe_state = ProbeState::Probing;
            }
        }

        let os = self.local_os;
        let local_data = Arc::clone(&self.local_data);
        let probing_flag = Arc::clone(&self.local_probing);
        let revision = Arc::clone(&self.revision);

        let task = move || {
            let (avail, execs, vars) = scan_local_path_and_env(os);
            let now = Instant::now();
            let next_rev = revision.fetch_add(1, Ordering::AcqRel) + 1;
            {
                let mut guard = local_data.write();
                guard.has_probed_path = !avail.is_empty();
                guard.available_commands = Arc::new(avail);
                guard.executables = Arc::from(execs);
                guard.env_vars = Arc::from(vars);
                guard.probed_at = Some(now);
                guard.probe_state = ProbeState::Ready;
                guard.revision = next_rev;
            }
            probing_flag.store(false, Ordering::Release);
            if let Some(n) = notify {
                n.notify_one();
            }
            tracing::debug!(revision = next_rev, "local environment PATH probe complete");
        };

        if let Some(handle) = runtime {
            handle.spawn_blocking(task);
        } else if std::thread::Builder::new()
            .name("pawsh-intellisense-env".to_string())
            .spawn(task)
            .is_err()
        {
            self.local_probing.store(false, Ordering::Release);
        }
    }

    /// Returns a read-only [`SessionEnvSnapshot`] scoped strictly to the session's locality,
    /// transport, and active shell.
    ///
    /// - True local (`is_local && !is_remote_or_wsl && transport_id == "local"`): shares the
    ///   cached local `$PATH` and env vars while applying the pane's active [`ShellDialect`] and
    ///   matching builtins.
    /// - Remote SSH, WSL, Docker, K8s, Mosh, Serial, Telnet: returns the session's isolated
    ///   probed snapshot (or a clean empty remote default) — **NEVER** leaks local host OS,
    ///   local `$PATH`, or local env vars!
    pub fn snapshot_for_session(
        &self,
        session_id: Option<SessionId>,
        is_local: bool,
        is_remote_or_wsl: bool,
        transport_id: &str,
        shell_program: Option<&str>,
    ) -> Arc<SessionEnvSnapshot> {
        let is_true_local = is_local && !is_remote_or_wsl && transport_id == "local";
        if is_true_local {
            let shell = if shell_program.is_some_and(|s| !s.trim().is_empty()) {
                ShellDialect::from_shell_program(shell_program, self.local_os)
            } else {
                self.default_local_shell
            };
            let guard = self.local_data.read();
            return Arc::new(SessionEnvSnapshot {
                os: self.local_os,
                distro: self.local_distro,
                shell,
                is_local: true,
                is_remote_or_wsl: false,
                probe_state: guard.probe_state,
                has_probed_path: guard.has_probed_path,
                available_commands: Arc::clone(&guard.available_commands),
                executables: Arc::clone(&guard.executables),
                builtins: builtins_for_dialect(shell),
                env_vars: Arc::clone(&guard.env_vars),
                revision: guard.revision,
            });
        }

        // Remote SSH / WSL / container / non-local transport: strictly isolated per session!
        if let Some(sid) = session_id
            && let Some(cached) = self.remote_sessions.read().get(&sid)
        {
            return Arc::clone(&cached.snapshot);
        }

        let fallback_shell = if shell_program.is_some_and(|s| !s.trim().is_empty()) {
            let candidate = ShellDialect::from_shell_program(shell_program, TargetOs::Unknown);
            // Ignore outer Windows host shell program when inside a remote SSH / WSL subshell.
            if candidate.is_windows_shell() && (transport_id != "local" || is_remote_or_wsl) {
                ShellDialect::Posix
            } else {
                candidate
            }
        } else {
            ShellDialect::Posix
        };

        Arc::new(SessionEnvSnapshot {
            os: TargetOs::Unknown,
            distro: LinuxDistro::Unknown,
            shell: fallback_shell,
            is_local: false,
            is_remote_or_wsl: true,
            probe_state: ProbeState::Unprobed,
            has_probed_path: false,
            available_commands: Arc::new(HashSet::new()),
            executables: Arc::from([]),
            builtins: builtins_for_dialect(fallback_shell),
            env_vars: Arc::from([]),
            revision: 0,
        })
    }

    /// Returns `true` if remote `session_id` at reconnect `epoch` has no fresh probed environment
    /// and is not currently probing or in error backoff.
    pub fn needs_remote_probe(&self, session_id: SessionId, epoch: u64) -> bool {
        if let Some(cached) = self.remote_sessions.read().get(&session_id)
            && cached.epoch == epoch
            && cached.fetched_at.elapsed() < REMOTE_PROBE_TTL
        {
            return false;
        }
        if self
            .remote_in_flight
            .lock()
            .get(&session_id)
            .is_some_and(|&in_epoch| in_epoch == epoch)
        {
            return false;
        }
        if let Some(&(failed_epoch, failed_at)) = self.remote_backoff.lock().get(&session_id)
            && failed_epoch == epoch
            && failed_at.elapsed() < REMOTE_PROBE_ERROR_BACKOFF
        {
            return false;
        }
        true
    }

    /// Atomically reserves the remote probe slot for `(session_id, epoch)`.
    /// Returns `false` if a probe for the same epoch is already in flight or fresh.
    pub fn begin_remote_probe(&self, session_id: SessionId, epoch: u64) -> bool {
        if !self.needs_remote_probe(session_id, epoch) {
            return false;
        }
        let mut guard = self.remote_in_flight.lock();
        if guard.get(&session_id).is_some_and(|&e| e == epoch) {
            return false;
        }
        guard.insert(session_id, epoch);
        true
    }

    /// Records a failed remote probe attempt, activating a short backoff for `(session_id, epoch)`.
    pub fn record_remote_probe_failure(&self, session_id: SessionId, epoch: u64) {
        {
            let mut in_flight = self.remote_in_flight.lock();
            if in_flight.get(&session_id).is_some_and(|&e| e == epoch) {
                in_flight.remove(&session_id);
            }
        }
        self.remote_backoff
            .lock()
            .insert(session_id, (epoch, Instant::now()));
    }

    /// Stores a probed remote [`SessionEnvSnapshot`] for `(session_id, epoch)` and bumps revision.
    pub fn store_remote_probe(
        &self,
        session_id: SessionId,
        epoch: u64,
        mut snapshot: SessionEnvSnapshot,
    ) {
        let next_rev = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        snapshot.revision = next_rev;
        snapshot.is_local = false;
        snapshot.is_remote_or_wsl = true;
        {
            let mut in_flight = self.remote_in_flight.lock();
            if in_flight.get(&session_id).is_some_and(|&e| e == epoch) {
                in_flight.remove(&session_id);
            }
        }
        self.remote_backoff.lock().remove(&session_id);
        self.remote_sessions.write().insert(
            session_id,
            CachedRemoteEnv {
                epoch,
                fetched_at: Instant::now(),
                snapshot: Arc::new(snapshot),
            },
        );
    }

    /// Removes all cached remote environment state for a closed session.
    pub fn clear_session(&self, session_id: SessionId) {
        self.remote_in_flight.lock().remove(&session_id);
        self.remote_backoff.lock().remove(&session_id);
        if self.remote_sessions.write().remove(&session_id).is_some() {
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Clears all cached remote session environments (called on plugin deactivate).
    pub fn clear_all_remote(&self) {
        self.remote_in_flight.lock().clear();
        self.remote_backoff.lock().clear();
        let mut sessions = self.remote_sessions.write();
        if !sessions.is_empty() {
            sessions.clear();
            self.revision.fetch_add(1, Ordering::Release);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            builtins: builtins_for_dialect(shell),
            env_vars: Arc::from([]),
            revision: 1,
        }
    }

    #[test]
    fn arch_debian_macos_and_windows_compatibility_filters_work_accurately() {
        // Arch Linux: rejects apt/dpkg/brew/winget, allows pacman/systemctl/builtins.
        let arch = make_env(TargetOs::Linux, LinuxDistro::Arch, ShellDialect::Posix);
        assert!(!is_command_compatible_with_env("apt", &arch));
        assert!(!is_command_compatible_with_env("apt-get", &arch));
        assert!(!is_command_compatible_with_env("dpkg", &arch));
        assert!(!is_command_compatible_with_env("winget", &arch));
        assert!(!is_command_compatible_with_env("dnf", &arch));
        assert!(is_command_compatible_with_env("pacman", &arch));
        assert!(is_command_compatible_with_env("yay", &arch));
        assert!(is_command_compatible_with_env("systemctl", &arch));
        assert!(is_command_compatible_with_env("cd", &arch));
        assert!(is_command_compatible_with_env("export", &arch));

        // Debian/Ubuntu: allows apt/apt-get, rejects pacman/brew-not-checked/winget.
        let ubuntu = make_env(TargetOs::Linux, LinuxDistro::Ubuntu, ShellDialect::Posix);
        assert!(is_command_compatible_with_env("apt", &ubuntu));
        assert!(is_command_compatible_with_env("apt-get", &ubuntu));
        assert!(is_command_compatible_with_env("dpkg", &ubuntu));
        assert!(!is_command_compatible_with_env("pacman", &ubuntu));
        assert!(!is_command_compatible_with_env("yay", &ubuntu));
        assert!(!is_command_compatible_with_env("winget", &ubuntu));

        // macOS: rejects apt/pacman/systemctl/winget, allows brew/open.
        let macos = make_env(TargetOs::MacOs, LinuxDistro::Unknown, ShellDialect::Posix);
        assert!(!is_command_compatible_with_env("apt", &macos));
        assert!(!is_command_compatible_with_env("pacman", &macos));
        assert!(!is_command_compatible_with_env("systemctl", &macos));
        assert!(!is_command_compatible_with_env("winget", &macos));
        assert!(is_command_compatible_with_env("brew", &macos));
        assert!(is_command_compatible_with_env("open", &macos));
        assert!(is_command_compatible_with_env("pbcopy", &macos));

        // Windows PowerShell: rejects apt/pacman/systemctl/brew, allows winget/wsl/Set-Location.
        let win = make_env(
            TargetOs::Windows,
            LinuxDistro::Unknown,
            ShellDialect::PowerShell,
        );
        assert!(!is_command_compatible_with_env("apt", &win));
        assert!(!is_command_compatible_with_env("pacman", &win));
        assert!(!is_command_compatible_with_env("systemctl", &win));
        assert!(!is_command_compatible_with_env("brew", &win));
        assert!(is_command_compatible_with_env("winget", &win));
        assert!(is_command_compatible_with_env("wsl", &win));
        assert!(is_command_compatible_with_env("Set-Location", &win));
        assert!(is_command_compatible_with_env("Get-ChildItem", &win));
    }

    #[test]
    fn sensitive_env_vars_are_strictly_redacted_while_safe_vars_keep_previews() {
        for secret in [
            "API_TOKEN",
            "GITHUB_TOKEN",
            "AWS_SECRET_ACCESS_KEY",
            "DB_PASSWORD",
            "MYSQL_PWD",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "OAUTH_AUTH_HEADER",
            "SSH_PRIVATE_KEY",
            "SESSION_COOKIE",
            "APP_SESSION_ID",
        ] {
            assert!(is_sensitive_env_var(secret), "{secret} must be redacted");
            assert_eq!(format_env_preview(secret, "super-secret-value"), None);
        }

        for safe in [
            "HOME", "USER", "SHELL", "EDITOR", "LANG", "PWD", "OLDPWD", "TERM", "PATH",
        ] {
            assert!(!is_sensitive_env_var(safe), "{safe} must stay visible");
            assert!(format_env_preview(safe, "/home/alice").is_some());
        }
    }

    #[test]
    fn parse_remote_env_probe_output_handles_arch_and_debian_ssh_hosts() {
        let arch_stdout = "\
Linux
NAME=\"Arch Linux\"
ID=arch
PRETTY_NAME=\"Arch Linux\"

__PAWSH_SHELL__=/usr/bin/zsh
__PAWSH_HOME__=/home/alice
__PAWSH_PATH__=/usr/local/bin:/usr/bin:/bin
__PAWSH_BINS__
pacman
git
rg
systemctl
";
        let arch_snap = parse_remote_env_probe_output(arch_stdout, 0);
        assert_eq!(arch_snap.os, TargetOs::Linux);
        assert_eq!(arch_snap.distro, LinuxDistro::Arch);
        assert_eq!(arch_snap.shell, ShellDialect::Posix);
        assert!(!arch_snap.is_local);
        assert!(arch_snap.is_remote_or_wsl);
        assert!(arch_snap.has_probed_path);
        assert_eq!(arch_snap.probe_state, ProbeState::Ready);
        assert!(is_command_compatible_with_env("pacman", &arch_snap));
        assert!(is_command_compatible_with_env("git", &arch_snap));
        assert!(!is_command_compatible_with_env("apt", &arch_snap));
        assert!(!is_command_compatible_with_env("docker", &arch_snap));
        assert!(arch_snap.env_vars.iter().any(|e| e.name.as_ref() == "HOME"));

        let debian_stdout = "\
Linux
NAME=\"Ubuntu\"
ID=ubuntu
ID_LIKE=debian

__PAWSH_SHELL__=/bin/bash
__PAWSH_HOME__=/root
__PAWSH_PATH__=/usr/sbin:/usr/bin:/bin
__PAWSH_BINS__
apt
apt-get
dpkg
git
";
        let deb_snap = parse_remote_env_probe_output(debian_stdout, 1);
        assert_eq!(deb_snap.os, TargetOs::Linux);
        assert_eq!(deb_snap.distro, LinuxDistro::Ubuntu);
        assert!(is_command_compatible_with_env("apt", &deb_snap));
        assert!(is_command_compatible_with_env("apt-get", &deb_snap));
        assert!(!is_command_compatible_with_env("pacman", &deb_snap));
        assert!(!is_command_compatible_with_env("winget", &deb_snap));
    }

    #[test]
    fn remote_and_wsl_sessions_never_leak_local_windows_path_or_env_vars() {
        let reg = SessionEnvRegistry::with_local_identity(
            TargetOs::Windows,
            LinuxDistro::Unknown,
            ShellDialect::PowerShell,
        );
        reg.probe_local_sync();

        let local_pwsh = reg.snapshot_for_session(None, true, false, "local", Some("pwsh.exe"));
        assert_eq!(local_pwsh.os, TargetOs::Windows);
        assert_eq!(local_pwsh.shell, ShellDialect::PowerShell);
        assert!(local_pwsh.is_local);
        assert!(local_pwsh.is_builtin("Set-Location"));

        // Local CMD tab shares PATH executables while switching dialect + builtins to CMD.
        let local_cmd = reg.snapshot_for_session(None, true, false, "local", Some("cmd.exe"));
        assert_eq!(local_cmd.shell, ShellDialect::Cmd);
        assert!(local_cmd.is_builtin("dir"));
        assert!(!local_cmd.is_builtin("Set-Location"));

        // Remote SSH session MUST NOT inherit local Windows OS, PATH, or env vars!
        let sid = SessionId::new();
        let remote = reg.snapshot_for_session(Some(sid), false, true, "ssh", Some("pwsh.exe"));
        assert!(!remote.is_local);
        assert!(remote.is_remote_or_wsl);
        assert_eq!(remote.os, TargetOs::Unknown);
        assert_eq!(remote.shell, ShellDialect::Posix);
        assert!(!remote.has_probed_path);
        assert!(remote.available_commands.is_empty());
        assert!(remote.executables.is_empty());
        assert!(remote.env_vars.is_empty());

        // WSL subshell on a local pane ALSO stays isolated from Windows host PATH/env!
        let wsl = reg.snapshot_for_session(Some(sid), true, true, "local", Some("pwsh.exe"));
        assert!(!wsl.is_local);
        assert!(wsl.is_remote_or_wsl);
        assert!(wsl.available_commands.is_empty());
        assert!(wsl.env_vars.is_empty());

        // Storing a remote probe updates only that session and cleans up on close.
        assert!(reg.needs_remote_probe(sid, 1));
        let probed = parse_remote_env_probe_output(
            "Linux\nID=arch\n__PAWSH_SHELL__=/usr/bin/fish\n__PAWSH_BINS__\npacman\n",
            0,
        );
        reg.store_remote_probe(sid, 1, probed);
        assert!(!reg.needs_remote_probe(sid, 1));
        assert!(reg.needs_remote_probe(sid, 2)); // new reconnect epoch triggers fresh probe
        let after = reg.snapshot_for_session(Some(sid), false, true, "ssh", None);
        assert_eq!(after.distro, LinuxDistro::Arch);
        assert_eq!(after.shell, ShellDialect::Fish);
        assert!(after.is_command_available("pacman"));

        reg.clear_session(sid);
        assert!(reg.needs_remote_probe(sid, 1));
    }
}
