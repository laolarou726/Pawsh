//! Embedded shell integration script assets, content-addressed atomic bundle materialization,
//! shell executable detection, and zero-rc-edit PTY spawn argument/environment planning.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// Internal marker env var placed in `LocalShellConfig.env` (e.g. by `pawsh -e <cmd>`)
/// to explicitly opt a spawned session out of automatic shell-integration injection.
/// Stripped from the child environment before spawning.
pub const PAWSH_DISABLE_SHELL_INTEGRATION_ENV: &str = "PAWSH_DISABLE_SHELL_INTEGRATION";

/// Environment variable set by Pawsh's embedded scripts to guarantee idempotency.
pub const PAWSH_SHELL_INTEGRATION_ENV: &str = "PAWSH_SHELL_INTEGRATION";

/// Default POSIX `XDG_DATA_DIRS` preserved when prepending Pawsh's fish `vendor_conf.d` root
/// while `XDG_DATA_DIRS` is initially unset or empty.
pub const DEFAULT_XDG_DATA_DIRS: &str = "/usr/local/share:/usr/share";

/// Embedded Zsh `ZDOTDIR` shim `.zshenv`.
pub const ZSH_ZSHENV_SCRIPT: &str = include_str!("scripts/zsh_zshenv.zsh");
/// Embedded Zsh `ZDOTDIR` shim `.zprofile`.
pub const ZSH_ZPROFILE_SCRIPT: &str = include_str!("scripts/zsh_zprofile.zsh");
/// Embedded Zsh `ZDOTDIR` shim `.zshrc`.
pub const ZSH_ZSHRC_SCRIPT: &str = include_str!("scripts/zsh_zshrc.zsh");
/// Embedded Zsh `ZDOTDIR` shim `.zlogin`.
pub const ZSH_ZLOGIN_SCRIPT: &str = include_str!("scripts/zsh_zlogin.zsh");
/// Embedded Zsh shell integration script (OSC 133 + OSC 7 + OSC 1337).
pub const ZSH_INIT_SCRIPT: &str = include_str!("scripts/zsh_init.zsh");

/// Embedded Bash `--rcfile` startup wrapper preserving login/non-login rc order.
pub const BASH_RCFILE_SCRIPT: &str = include_str!("scripts/bash_rcfile.bash");
/// Embedded Bash shell integration script (OSC 133 + OSC 7 + OSC 1337).
pub const BASH_INIT_SCRIPT: &str = include_str!("scripts/bash_init.bash");

/// Embedded Fish shell integration script loaded via `XDG_DATA_DIRS` `vendor_conf.d`.
pub const FISH_INIT_SCRIPT: &str = include_str!("scripts/fish_init.fish");

/// Embedded PowerShell (`pwsh` / Windows PowerShell) shell integration script.
pub const PWSH_INIT_SCRIPT: &str = include_str!("scripts/pwsh_init.ps1");

/// Embedded Nushell shell integration script.
pub const NU_INIT_SCRIPT: &str = include_str!("scripts/nu_init.nu");

const BUNDLE_FILES: &[(&str, &str)] = &[
    ("zsh/.zshenv", ZSH_ZSHENV_SCRIPT),
    ("zsh/.zprofile", ZSH_ZPROFILE_SCRIPT),
    ("zsh/.zshrc", ZSH_ZSHRC_SCRIPT),
    ("zsh/.zlogin", ZSH_ZLOGIN_SCRIPT),
    ("zsh/pawsh_init.zsh", ZSH_INIT_SCRIPT),
    ("bash/pawsh_bashrc.bash", BASH_RCFILE_SCRIPT),
    ("bash/pawsh_init.bash", BASH_INIT_SCRIPT),
    (
        "fish/fish/vendor_conf.d/pawsh_shell_integration.fish",
        FISH_INIT_SCRIPT,
    ),
    ("pwsh/pawsh_init.ps1", PWSH_INIT_SCRIPT),
    ("nu/pawsh_init.nu", NU_INIT_SCRIPT),
];

/// Interactive shells supported by Pawsh's zero-rc-edit automatic shell-integration injector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SupportedShell {
    Zsh,
    Bash,
    Fish,
    PowerShell,
    Nushell,
}

impl SupportedShell {
    /// Canonical lowercase shell identifier.
    #[inline]
    pub const fn id(self) -> &'static str {
        match self {
            Self::Zsh => "zsh",
            Self::Bash => "bash",
            Self::Fish => "fish",
            Self::PowerShell => "pwsh",
            Self::Nushell => "nu",
        }
    }

    /// Detects a supported interactive shell from its executable path or basename.
    pub fn detect(program: &str) -> Option<Self> {
        let base = program
            .trim()
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(program)
            .trim_start_matches('-')
            .to_ascii_lowercase();
        match base.as_str() {
            "zsh" | "zsh.exe" => Some(Self::Zsh),
            "bash" | "bash.exe" => Some(Self::Bash),
            "fish" | "fish.exe" => Some(Self::Fish),
            "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe" => Some(Self::PowerShell),
            "nu" | "nu.exe" => Some(Self::Nushell),
            _ => None,
        }
    }
}

/// Content-addressed materialized shell-integration script bundle on disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MaterializedBundle {
    pub version_hash: String,
    pub root_dir: PathBuf,
    pub zsh_dir: PathBuf,
    pub bash_rcfile: PathBuf,
    pub fish_xdg_dir: PathBuf,
    pub pwsh_init: PathBuf,
    pub nu_init: PathBuf,
}

/// Computed argv and environment transformations applied to a PTY `CommandBuilder` in `auto` mode.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellInjectionPlan {
    pub shell: SupportedShell,
    pub args: Vec<String>,
    pub env_set: BTreeMap<String, String>,
    pub env_remove: Vec<String>,
}

/// Computes the deterministic 16-hex-character SHA-256 content hash of all embedded scripts.
pub fn bundle_content_hash() -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"pawsh-shell-integration-v1\n");
    for &(rel_path, content) in BUNDLE_FILES {
        hasher.update(rel_path.as_bytes());
        hasher.update(b"\0");
        hasher.update(content.as_bytes());
        hasher.update(b"\0");
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Returns Pawsh's default runtime/cache root directory for shell-integration bundles.
pub fn default_runtime_base_dir() -> PathBuf {
    if let Some(cache) = dirs::cache_dir() {
        return cache.join("pawsh").join("shell-integration");
    }
    if let Some(data_local) = dirs::data_local_dir() {
        return data_local.join("pawsh").join("shell-integration");
    }
    #[cfg(unix)]
    let user_tag = {
        std::env::var("USER")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "user".to_string())
    };
    #[cfg(not(unix))]
    let user_tag = std::env::var("USERNAME")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "user".to_string());

    std::env::temp_dir().join(format!("pawsh-shell-integration-{user_tag}"))
}

/// Materializes (or reuses) the content-hash-versioned embedded script bundle under `base_dir`
/// using crash-safe atomic file writes and private `0700`/`0600` Unix permissions.
pub fn ensure_bundle_materialized(base_dir: &Path) -> io::Result<MaterializedBundle> {
    let version_hash = bundle_content_hash();
    let root_dir = base_dir.join(format!("v-{version_hash}"));
    let sentinel = root_dir.join(".ready");

    let bundle = MaterializedBundle {
        version_hash: version_hash.clone(),
        zsh_dir: root_dir.join("zsh"),
        bash_rcfile: root_dir.join("bash").join("pawsh_bashrc.bash"),
        fish_xdg_dir: root_dir.join("fish"),
        pwsh_init: root_dir.join("pwsh").join("pawsh_init.ps1"),
        nu_init: root_dir.join("nu").join("pawsh_init.nu"),
        root_dir: root_dir.clone(),
    };

    let all_present = sentinel.is_file()
        && BUNDLE_FILES
            .iter()
            .all(|(rel, _)| root_dir.join(rel).is_file())
        && std::fs::read_to_string(&sentinel).is_ok_and(|s| s.trim() == version_hash);

    if all_present {
        return Ok(bundle);
    }

    ensure_private_dir(base_dir)?;
    ensure_private_dir(&root_dir)?;

    for &(rel_path, content) in BUNDLE_FILES {
        let target = root_dir.join(rel_path);
        if let Some(parent) = target.parent() {
            ensure_private_dir(parent)?;
        }
        pawsh_core::fs::atomic_write_with_mode(&target, content.as_bytes(), Some(0o600))?;
    }

    pawsh_core::fs::atomic_write_with_mode(&sentinel, version_hash.as_bytes(), Some(0o600))?;
    Ok(bundle)
}

fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Plans argv and environment mutations for automatic zero-rc-edit shell integration.
///
/// Returns `None` when:
/// - `program` is not a supported interactive shell (`zsh`, `bash`, `fish`, `pwsh`, `nu`),
/// - `args` indicate a non-interactive / ephemeral command (e.g. `-c`, `-File`, script file,
///   `--norc`, `-f`, `-NoProfile`, `--help`), or
/// - the shell explicitly opted out via environment (`PAWSH_DISABLE_SHELL_INTEGRATION=1` or
///   pre-set `PAWSH_SHELL_INTEGRATION`).
pub fn plan_shell_injection<'a, F>(
    program: &str,
    args: &[String],
    bundle: &MaterializedBundle,
    get_env: F,
) -> Option<ShellInjectionPlan>
where
    F: Fn(&str) -> Option<&'a str>,
{
    if get_env(PAWSH_DISABLE_SHELL_INTEGRATION_ENV).is_some_and(is_truthy_env) {
        return None;
    }
    if get_env(PAWSH_SHELL_INTEGRATION_ENV).is_some_and(|v| !v.trim().is_empty()) {
        return None;
    }

    let shell = SupportedShell::detect(program)?;
    match shell {
        SupportedShell::Zsh => plan_zsh_injection(args, bundle, &get_env),
        SupportedShell::Bash => plan_bash_injection(args, bundle),
        SupportedShell::Fish => plan_fish_injection(args, bundle, &get_env),
        SupportedShell::PowerShell => plan_pwsh_injection(args, bundle),
        SupportedShell::Nushell => plan_nu_injection(args, bundle),
    }
}

fn is_truthy_env(val: &str) -> bool {
    matches!(
        val.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "yes" | "on"
    )
}

fn plan_zsh_injection<'a, F>(
    args: &[String],
    bundle: &MaterializedBundle,
    get_env: &F,
) -> Option<ShellInjectionPlan>
where
    F: Fn(&str) -> Option<&'a str>,
{
    if !is_injectable_zsh_args(args) {
        return None;
    }

    let zsh_dir = bundle.zsh_dir.to_string_lossy().into_owned();
    let mut env_set = BTreeMap::new();
    let mut env_remove = Vec::new();

    match get_env("ZDOTDIR").map(str::trim).filter(|s| !s.is_empty()) {
        Some(orig) if orig != zsh_dir => {
            env_set.insert("PAWSH_ORIG_ZDOTDIR".to_string(), orig.to_string());
            env_set.insert("PAWSH_ORIG_ZDOTDIR_SET".to_string(), "1".to_string());
        }
        _ => {
            env_remove.push("PAWSH_ORIG_ZDOTDIR".to_string());
            env_remove.push("PAWSH_ORIG_ZDOTDIR_SET".to_string());
        }
    }

    env_set.insert("PAWSH_ZDOTDIR".to_string(), zsh_dir.clone());
    env_set.insert("ZDOTDIR".to_string(), zsh_dir);

    Some(ShellInjectionPlan {
        shell: SupportedShell::Zsh,
        args: args.to_vec(),
        env_set,
        env_remove,
    })
}

fn is_injectable_zsh_args(args: &[String]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            // Positional script arguments after `--` indicate script execution.
            return i + 1 >= args.len();
        }
        if arg == "-o" || arg == "+o" {
            if let Some(opt_name) = args.get(i + 1) {
                let norm = opt_name.trim().to_ascii_lowercase().replace('_', "");
                if norm == "norcs" || norm == "noglobalrcs" {
                    return false;
                }
            }
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            let lower = arg.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "--no-rcs" | "--norcs" | "--help" | "--version" | "--command"
            ) {
                return false;
            }
            i += 1;
            continue;
        }
        if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            // `-c` command, `-s` stdin, `-f` no-rcs, `-h` help, `-v` version.
            if short
                .chars()
                .any(|ch| matches!(ch, 'c' | 's' | 'f' | 'h' | 'v'))
            {
                return false;
            }
            if short == "o" {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }
        if arg.starts_with('+') && arg.len() > 1 {
            i += 1;
            continue;
        }
        // Any non-option positional argument is a script path to execute.
        return false;
    }
    true
}

fn plan_bash_injection(args: &[String], bundle: &MaterializedBundle) -> Option<ShellInjectionPlan> {
    let mut is_login = false;
    let mut cleaned_args = Vec::with_capacity(args.len() + 2);
    let mut i = 0usize;

    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            if i + 1 < args.len() {
                return None;
            }
            break;
        }
        if arg == "--login" {
            is_login = true;
            i += 1;
            continue;
        }
        if arg == "-O" || arg == "+O" {
            cleaned_args.push(args[i].clone());
            if let Some(val) = args.get(i + 1) {
                cleaned_args.push(val.clone());
            }
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            let lower = arg.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "--norc"
                    | "--noprofile"
                    | "--rcfile"
                    | "--init-file"
                    | "--posix"
                    | "--restricted"
                    | "--help"
                    | "--version"
                    | "--dump-strings"
                    | "--dump-po-strings"
                    | "--debugger"
            ) || lower.starts_with("--rcfile=")
                || lower.starts_with("--init-file=")
            {
                return None;
            }
            cleaned_args.push(args[i].clone());
            i += 1;
            continue;
        }
        if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            // `-c` command, `-s` stdin, `-r` restricted, `-h` help.
            if short.chars().any(|ch| matches!(ch, 'c' | 's' | 'r')) {
                return None;
            }
            if short.contains('l') {
                is_login = true;
                let rest: String = short.chars().filter(|&ch| ch != 'l').collect();
                if !rest.is_empty() {
                    cleaned_args.push(format!("-{rest}"));
                }
            } else {
                cleaned_args.push(args[i].clone());
            }
            i += 1;
            continue;
        }
        if arg.starts_with('+') && arg.len() > 1 {
            cleaned_args.push(args[i].clone());
            i += 1;
            continue;
        }
        // Positional script file argument -> non-interactive execution.
        return None;
    }

    let rcfile = bundle.bash_rcfile.to_string_lossy().into_owned();
    let mut final_args = Vec::with_capacity(cleaned_args.len() + 2);
    final_args.push("--rcfile".to_string());
    final_args.push(rcfile);
    final_args.extend(cleaned_args);

    let mut env_set = BTreeMap::new();
    let mut env_remove = Vec::new();
    if is_login {
        env_set.insert("PAWSH_BASH_LOGIN".to_string(), "1".to_string());
    } else {
        env_remove.push("PAWSH_BASH_LOGIN".to_string());
    }

    Some(ShellInjectionPlan {
        shell: SupportedShell::Bash,
        args: final_args,
        env_set,
        env_remove,
    })
}

fn plan_fish_injection<'a, F>(
    args: &[String],
    bundle: &MaterializedBundle,
    get_env: &F,
) -> Option<ShellInjectionPlan>
where
    F: Fn(&str) -> Option<&'a str>,
{
    if !is_injectable_fish_args(args) {
        return None;
    }

    let fish_dir = bundle.fish_xdg_dir.to_string_lossy().into_owned();
    // Guard against colon inside path on Unix `XDG_DATA_DIRS` list (Windows drive prefixes use `:`).
    #[cfg(unix)]
    if fish_dir.contains(':') {
        return None;
    }

    let existing = get_env("XDG_DATA_DIRS")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_XDG_DATA_DIRS);

    let mut parts: Vec<&str> = Vec::new();
    parts.push(&fish_dir);
    for entry in existing.split(':') {
        let trimmed = entry.trim();
        if !trimmed.is_empty() && trimmed != fish_dir {
            parts.push(trimmed);
        }
    }

    let mut env_set = BTreeMap::new();
    env_set.insert("XDG_DATA_DIRS".to_string(), parts.join(":"));

    Some(ShellInjectionPlan {
        shell: SupportedShell::Fish,
        args: args.to_vec(),
        env_set,
        env_remove: Vec::new(),
    })
}

fn is_injectable_fish_args(args: &[String]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return i + 1 >= args.len();
        }
        if matches!(
            arg,
            "-C" | "--init-command"
                | "-d"
                | "--debug"
                | "-o"
                | "--debug-output"
                | "-f"
                | "--features"
        ) {
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            let lower = arg.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "--command" | "--no-config" | "--help" | "--version" | "--no-execute"
            ) || lower.starts_with("--command=")
            {
                return false;
            }
            i += 1;
            continue;
        }
        if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            if short
                .chars()
                .any(|ch| matches!(ch, 'c' | 'N' | 'n' | 'h' | 'v'))
            {
                return false;
            }
            i += 1;
            continue;
        }
        // Positional script argument.
        return false;
    }
    true
}

fn plan_pwsh_injection(args: &[String], bundle: &MaterializedBundle) -> Option<ShellInjectionPlan> {
    if !is_injectable_pwsh_args(args) {
        return None;
    }

    let mut final_args = args.to_vec();
    let has_no_exit = final_args.iter().any(|a| {
        let lower = a.to_ascii_lowercase();
        matches!(lower.as_str(), "-noexit" | "-noe" | "/noexit")
    });
    if !has_no_exit {
        final_args.push("-NoExit".to_string());
    }

    let escaped = escape_pwsh_single_quoted(&bundle.pwsh_init.to_string_lossy());
    final_args.push("-Command".to_string());
    final_args.push(format!(". '{escaped}'"));

    Some(ShellInjectionPlan {
        shell: SupportedShell::PowerShell,
        args: final_args,
        env_set: BTreeMap::new(),
        env_remove: Vec::new(),
    })
}

/// Escapes a string for literal inclusion inside PowerShell single quotes (`'...'`).
pub fn escape_pwsh_single_quoted(raw: &str) -> String {
    raw.replace('\'', "''")
}

fn is_injectable_pwsh_args(args: &[String]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        let raw = args[i].as_str();
        let lower = raw.to_ascii_lowercase();
        let norm = lower.strip_prefix('/').unwrap_or(&lower);
        let norm = norm.strip_prefix("--").map_or(norm, |s| s);
        let flag = norm.strip_prefix('-').unwrap_or(norm);

        if raw.starts_with('-') || raw.starts_with('/') {
            // Flags that take a following value argument without making the session non-interactive.
            if matches!(
                flag,
                "workingdirectory"
                    | "wd"
                    | "executionpolicy"
                    | "ep"
                    | "windowstyle"
                    | "w"
                    | "inputformat"
                    | "if"
                    | "outputformat"
                    | "of"
                    | "configurationname"
                    | "config"
                    | "custompipename"
                    | "settingsfile"
            ) {
                i += 2;
                continue;
            }
            // Non-interactive, explicit command/file, or no-profile flags -> skip injection.
            if matches!(
                flag,
                "c" | "command"
                    | "f"
                    | "file"
                    | "e"
                    | "ec"
                    | "enc"
                    | "encodedcommand"
                    | "noninteractive"
                    | "noni"
                    | "noprofile"
                    | "nop"
                    | "h"
                    | "help"
                    | "?"
                    | "v"
                    | "version"
                    | "s"
                    | "sshs"
                    | "sshservermode"
            ) || flag.starts_with("command:")
                || flag.starts_with("file:")
                || flag.starts_with("encodedcommand:")
            {
                return false;
            }
            i += 1;
            continue;
        }

        // Positional script/command argument -> skip injection.
        return false;
    }
    true
}

fn plan_nu_injection(args: &[String], bundle: &MaterializedBundle) -> Option<ShellInjectionPlan> {
    if !is_injectable_nu_args(args) {
        return None;
    }

    let source_expr = build_nu_source_expr(&bundle.nu_init.to_string_lossy());
    let mut final_args = args.to_vec();
    final_args.push("-e".to_string());
    final_args.push(source_expr);

    Some(ShellInjectionPlan {
        shell: SupportedShell::Nushell,
        args: final_args,
        env_set: BTreeMap::new(),
        env_remove: Vec::new(),
    })
}

fn build_nu_source_expr(path: &str) -> String {
    if path.contains('\'') {
        let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
        format!("source \"{escaped}\"")
    } else {
        format!("source '{path}'")
    }
}

fn is_injectable_nu_args(args: &[String]) -> bool {
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return i + 1 >= args.len();
        }
        if matches!(
            arg,
            "-I" | "--include-path" | "-t" | "--threads" | "--log-level" | "--log-target"
        ) {
            i += 2;
            continue;
        }
        if arg.starts_with("--") {
            let lower = arg.to_ascii_lowercase();
            if matches!(
                lower.as_str(),
                "--commands"
                    | "--execute"
                    | "--no-config-file"
                    | "--config"
                    | "--env-config"
                    | "--help"
                    | "--version"
                    | "--ide-check"
                    | "--ide-ast"
                    | "--ide-complete"
                    | "--ide-goto-def"
                    | "--ide-hover"
            ) || lower.starts_with("--commands=")
                || lower.starts_with("--execute=")
                || lower.starts_with("--config=")
                || lower.starts_with("--env-config=")
            {
                return false;
            }
            i += 1;
            continue;
        }
        if let Some(short) = arg.strip_prefix('-').filter(|s| !s.is_empty()) {
            if short
                .chars()
                .any(|ch| matches!(ch, 'c' | 'e' | 'n' | 'h' | 'v'))
            {
                return false;
            }
            i += 1;
            continue;
        }
        // Positional script file -> skip injection.
        return false;
    }
    true
}
