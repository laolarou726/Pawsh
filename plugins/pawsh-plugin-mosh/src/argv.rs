//! Local `mosh` / `mosh-client` / Windows WSL detection and injection-safe direct-argv
//! command builder.

use crate::model::{MoshPluginConfig, MoshProfile};
use pawsh_core::TransportError;
use std::path::{Path, PathBuf};

/// Detected local Mosh installation state (native binary + optional Windows WSL fallback).
#[allow(
    clippy::struct_field_names,
    reason = "explicit *_path field names clarify which detected binary each optional path refers to"
)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MoshEnvironmentStatus {
    pub mosh_path: Option<PathBuf>,
    pub mosh_client_path: Option<PathBuf>,
    pub wsl_path: Option<PathBuf>,
}

impl MoshEnvironmentStatus {
    #[inline]
    pub fn native_available(&self) -> bool {
        self.mosh_path.is_some()
    }

    #[inline]
    pub fn wsl_available(&self) -> bool {
        self.wsl_path.is_some()
    }

    /// Returns `true` if a session can be launched via either native `mosh` or WSL fallback.
    pub fn can_launch(&self, use_wsl_fallback: bool) -> bool {
        self.native_available() || (use_wsl_fallback && self.wsl_available())
    }
}

/// Validated direct-argv command ready for `portable-pty` (`CommandBuilder`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MoshCommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub uses_wsl: bool,
    pub display_command: String,
}

/// Checks whether `binary` resolves to an existing executable file on disk or via `PATH`.
pub fn detect_binary_on_path(binary: &str) -> Option<PathBuf> {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return None;
    }

    let direct = Path::new(trimmed);
    if trimmed.contains('/') || trimmed.contains('\\') {
        return direct.is_file().then(|| direct.to_path_buf());
    }

    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(trimmed);
        if candidate.is_file() {
            return Some(candidate);
        }
        #[cfg(target_os = "windows")]
        if direct.extension().is_none() {
            let pathext =
                std::env::var("PATHEXT").unwrap_or_else(|_| ".EXE;.CMD;.BAT;.COM".to_string());
            for ext in pathext.split(';').filter(|e| !e.trim().is_empty()) {
                let with_ext = dir.join(format!("{trimmed}{}", ext.trim()));
                if with_ext.is_file() {
                    return Some(with_ext);
                }
            }
        }
    }
    None
}

/// Probes the local system for `mosh`, `mosh-client`, and (on Windows) `wsl.exe`.
pub fn detect_mosh_environment(configured_binary: &str) -> MoshEnvironmentStatus {
    let bin = if configured_binary.trim().is_empty() {
        "mosh"
    } else {
        configured_binary.trim()
    };
    let mosh_path = detect_binary_on_path(bin);
    let mosh_client_path = detect_binary_on_path("mosh-client");
    #[cfg(target_os = "windows")]
    let wsl_path = detect_binary_on_path("wsl.exe").or_else(|| detect_binary_on_path("wsl"));
    #[cfg(not(target_os = "windows"))]
    let wsl_path = None;

    MoshEnvironmentStatus {
        mosh_path,
        mosh_client_path,
        wsl_path,
    }
}

/// Validates a host, username, jump target, or distro name against whitespace, control characters,
/// shell metacharacters, and leading-dash CLI option injection.
fn validate_token(field: &str, value: &str) -> Result<String, TransportError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(TransportError::ConnectionFailed(format!(
            "{field} must not be empty"
        )));
    }
    if trimmed.starts_with('-') {
        return Err(TransportError::ConnectionFailed(format!(
            "{field} '{trimmed}' must not start with '-'"
        )));
    }
    if trimmed.chars().any(|c| {
        c.is_control()
            || c.is_whitespace()
            || matches!(
                c,
                '\0' | '\''
                    | '"'
                    | ';'
                    | '&'
                    | '|'
                    | '`'
                    | '$'
                    | '('
                    | ')'
                    | '<'
                    | '>'
                    | '*'
                    | '?'
                    | '{'
                    | '}'
                    | '!'
                    | '\\'
            )
    }) {
        return Err(TransportError::ConnectionFailed(format!(
            "{field} '{trimmed}' contains unsafe characters"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validates a remote `mosh-server` binary path (strict safe path characters; prevents remote
/// command injection when `mosh` executes `--server` over SSH).
fn validate_remote_server_path(path: &str) -> Result<String, TransportError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(TransportError::ConnectionFailed(
            "mosh-server path must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-' | '+'))
    {
        return Err(TransportError::ConnectionFailed(format!(
            "invalid remote mosh-server path '{trimmed}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validates an SSH identity file path (rejecting control characters, NULs, and shell metacharacters).
fn validate_identity_path(path: &str) -> Result<String, TransportError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(TransportError::ConnectionFailed(
            "SSH identity file path must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-')
        || trimmed.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '\0' | '\'' | '"' | ';' | '&' | '|' | '`' | '$' | '(' | ')' | '<' | '>' | '!'
                )
        })
    {
        return Err(TransportError::ConnectionFailed(format!(
            "invalid SSH identity path '{trimmed}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// Converts a Windows drive path (e.g. `C:\Users\dev\.ssh\id_ed25519`) to its WSL mount path
/// (`/mnt/c/Users/dev/.ssh/id_ed25519`); leaves Unix/tilde paths untouched.
pub fn normalize_identity_path_for_wsl(path: &str) -> String {
    let bytes = path.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        let drive = (bytes[0] as char).to_ascii_lowercase();
        let rest = path[3..].replace('\\', "/");
        format!("/mnt/{drive}/{rest}")
    } else {
        path.to_string()
    }
}

/// Validates an OpenSSH `-o Key=Value` extra option.
fn validate_ssh_option(opt: &str) -> Result<String, TransportError> {
    let trimmed = opt.trim();
    let Some((key, val)) = trimmed.split_once('=') else {
        return Err(TransportError::ConnectionFailed(format!(
            "SSH option '{trimmed}' must use Key=Value format"
        )));
    };
    if key.is_empty()
        || val.is_empty()
        || !key.chars().all(|c| c.is_ascii_alphanumeric())
        || val.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '\0' | '\'' | '"' | ';' | '&' | '|' | '`' | '$')
        })
    {
        return Err(TransportError::ConnectionFailed(format!(
            "invalid SSH option '{trimmed}'"
        )));
    }
    Ok(format!("{key}={val}"))
}

/// Builds a validated direct-argv [`MoshCommandSpec`] using the provided environment status.
///
/// Never spawns a host shell; all arguments are passed directly to `portable-pty` `CommandBuilder`.
pub fn build_mosh_argv_with_env(
    profile: &MoshProfile,
    config: &MoshPluginConfig,
    env: &MoshEnvironmentStatus,
) -> Result<MoshCommandSpec, TransportError> {
    let host = validate_token("host", &profile.host)?;
    let user = match profile
        .username
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(u) => Some(validate_token("username", u)?),
        None => None,
    };

    if !profile.udp_port_range.is_valid() {
        return Err(TransportError::ConnectionFailed(format!(
            "invalid UDP port range '{}'",
            profile.udp_port_range
        )));
    }

    let ssh_port = if profile.ssh_port == 0 {
        22
    } else {
        profile.ssh_port
    };

    let want_wsl = profile.use_wsl || (!env.native_available() && config.use_wsl_fallback);
    let (program, mut prefix_args, uses_wsl) = if want_wsl && env.wsl_available() {
        let wsl_prog = env.wsl_path.as_ref().map_or_else(
            || "wsl.exe".to_string(),
            |p| p.to_string_lossy().into_owned(),
        );
        let mut wsl_args = Vec::new();
        let distro = profile
            .wsl_distro
            .as_deref()
            .or(config.default_wsl_distro.as_deref())
            .map(str::trim)
            .filter(|d| !d.is_empty());
        if let Some(d) = distro {
            let valid_distro = validate_token("wsl_distro", d)?;
            wsl_args.push("-d".to_string());
            wsl_args.push(valid_distro);
        }
        wsl_args.push("--".to_string());
        wsl_args.push("mosh".to_string());
        (wsl_prog, wsl_args, true)
    } else if env.native_available() {
        let mosh_prog = env.mosh_path.as_ref().map_or_else(
            || config.mosh_binary.trim().to_string(),
            |p| p.to_string_lossy().into_owned(),
        );
        (mosh_prog, Vec::new(), false)
    } else {
        return Err(TransportError::ConnectionFailed(
            missing_mosh_install_guidance(config.use_wsl_fallback),
        ));
    };

    let mut mosh_args: Vec<String> = Vec::new();
    mosh_args.push(format!("--predict={}", profile.predict.cli_value()));
    mosh_args.push("-p".to_string());
    mosh_args.push(profile.udp_port_range.to_cli_arg());

    let effective_server = profile
        .server_path
        .as_deref()
        .or(config.default_server_path.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(srv) = effective_server {
        let valid_srv = validate_remote_server_path(srv)?;
        mosh_args.push(format!("--server={valid_srv}"));
    }

    // Build `--ssh=...` only when custom SSH parameters are requested.
    let mut ssh_parts: Vec<String> = Vec::new();
    if ssh_port != 22 {
        ssh_parts.push("-p".to_string());
        ssh_parts.push(ssh_port.to_string());
    }
    if let Some(id_file) = profile
        .identity_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let valid_id = validate_identity_path(id_file)?;
        let effective_id = if uses_wsl {
            normalize_identity_path_for_wsl(&valid_id)
        } else {
            valid_id
        };
        ssh_parts.push("-i".to_string());
        if effective_id.contains(' ') {
            ssh_parts.push(format!("'{effective_id}'"));
        } else {
            ssh_parts.push(effective_id);
        }
    }
    if let Some(jump) = profile
        .proxy_jump
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let valid_jump = validate_token("proxy_jump", jump)?;
        ssh_parts.push("-J".to_string());
        ssh_parts.push(valid_jump);
    }
    for extra in &profile.ssh_extra_options {
        let trimmed = extra.trim();
        if trimmed.is_empty() {
            continue;
        }
        let valid_opt = validate_ssh_option(trimmed)?;
        ssh_parts.push("-o".to_string());
        ssh_parts.push(valid_opt);
    }

    if !ssh_parts.is_empty() {
        let mut ssh_cmd = String::from("ssh ");
        ssh_cmd.push_str(&ssh_parts.join(" "));
        mosh_args.push(format!("--ssh={ssh_cmd}"));
    }

    mosh_args.push("--".to_string());
    let destination = match user {
        Some(u) => format!("{u}@{host}"),
        None => host,
    };
    mosh_args.push(destination);

    prefix_args.extend(mosh_args);
    let display_command = format_display_command(&program, &prefix_args);

    Ok(MoshCommandSpec {
        program,
        args: prefix_args,
        uses_wsl,
        display_command,
    })
}

/// Builds a validated direct-argv [`MoshCommandSpec`] probing the live host environment.
pub fn build_mosh_argv(
    profile: &MoshProfile,
    config: &MoshPluginConfig,
) -> Result<MoshCommandSpec, TransportError> {
    let env = detect_mosh_environment(&config.mosh_binary);
    build_mosh_argv_with_env(profile, config, &env)
}

/// Returns a helpful installation guidance string when `mosh` is missing locally.
pub fn missing_mosh_install_guidance(wsl_fallback_enabled: bool) -> String {
    let localized = pawsh_core::t_static(crate::i18n::MoshKey::ErrorNotInstalled.key());
    if localized.as_ref() != crate::i18n::MoshKey::ErrorNotInstalled.key() {
        return localized.into_owned();
    }
    if cfg!(target_os = "macos") {
        "mosh CLI was not found on PATH. Install it with `brew install mosh` and ensure your remote host has `mosh-server` installed.".to_string()
    } else if cfg!(target_os = "windows") {
        if wsl_fallback_enabled {
            "Neither native `mosh` nor `wsl.exe` was found. Install WSL (`wsl --install`) and run `sudo apt install mosh` inside your WSL distribution.".to_string()
        } else {
            "Native `mosh` was not found on PATH. Enable Windows WSL fallback in Preferences -> Mosh and install `mosh` inside WSL (`sudo apt install mosh`).".to_string()
        }
    } else {
        "mosh CLI was not found on PATH. Install it via your package manager (e.g. `sudo apt install mosh` / `sudo dnf install mosh` / `sudo pacman -S mosh`).".to_string()
    }
}

fn format_display_command(program: &str, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(program.to_string());
    for arg in args {
        if arg.contains(' ') {
            parts.push(format!("\"{arg}\""));
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{MoshPredictMode, MoshUdpPortRange};

    #[test]
    fn builds_native_mosh_argv_with_ssh_and_udp_options() {
        let env = MoshEnvironmentStatus {
            mosh_path: Some(PathBuf::from("/usr/bin/mosh")),
            mosh_client_path: Some(PathBuf::from("/usr/bin/mosh-client")),
            wsl_path: None,
        };
        let cfg = MoshPluginConfig::default();
        let profile = MoshProfile {
            host: "edge.example.com".to_string(),
            username: Some("ops".to_string()),
            ssh_port: 2222,
            udp_port_range: MoshUdpPortRange {
                start: 60010,
                end: Some(60050),
            },
            server_path: Some("/usr/local/bin/mosh-server".to_string()),
            predict: MoshPredictMode::Always,
            identity_file: Some("/home/ops/.ssh/id_ed25519".to_string()),
            proxy_jump: Some("bastion.internal".to_string()),
            ssh_extra_options: vec!["ServerAliveInterval=30".to_string()],
            ..MoshProfile::default()
        };

        let spec = build_mosh_argv_with_env(&profile, &cfg, &env).unwrap();
        assert!(!spec.uses_wsl);
        assert_eq!(spec.program, "/usr/bin/mosh");
        assert_eq!(
            spec.args,
            vec![
                "--predict=always",
                "-p",
                "60010:60050",
                "--server=/usr/local/bin/mosh-server",
                "--ssh=ssh -p 2222 -i /home/ops/.ssh/id_ed25519 -J bastion.internal -o ServerAliveInterval=30",
                "--",
                "ops@edge.example.com",
            ]
        );
    }

    #[test]
    fn builds_windows_wsl_fallback_argv_cleanly() {
        let env = MoshEnvironmentStatus {
            mosh_path: None,
            mosh_client_path: None,
            wsl_path: Some(PathBuf::from("C:\\Windows\\System32\\wsl.exe")),
        };
        let cfg = MoshPluginConfig {
            use_wsl_fallback: true,
            default_wsl_distro: Some("Ubuntu-24.04".to_string()),
            ..MoshPluginConfig::default()
        };
        let profile = MoshProfile {
            host: "10.0.1.9".to_string(),
            username: Some("dev".to_string()),
            ..MoshProfile::default()
        };

        let spec = build_mosh_argv_with_env(&profile, &cfg, &env).unwrap();
        assert!(spec.uses_wsl);
        assert_eq!(spec.program, "C:\\Windows\\System32\\wsl.exe");
        assert_eq!(
            spec.args,
            vec![
                "-d",
                "Ubuntu-24.04",
                "--",
                "mosh",
                "--predict=adaptive",
                "-p",
                "60000:61000",
                "--",
                "dev@10.0.1.9",
            ]
        );
    }

    #[test]
    fn returns_clear_error_when_mosh_and_wsl_are_absent() {
        let env = MoshEnvironmentStatus::default();
        let cfg = MoshPluginConfig {
            use_wsl_fallback: true,
            ..MoshPluginConfig::default()
        };
        let profile = MoshProfile::new("example.com");
        let err = build_mosh_argv_with_env(&profile, &cfg, &env).unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("mosh") || msg.contains("Mosh"));
    }

    #[test]
    fn rejects_option_and_command_injection_in_mosh_fields() {
        let env = MoshEnvironmentStatus {
            mosh_path: Some(PathBuf::from("/usr/bin/mosh")),
            mosh_client_path: None,
            wsl_path: None,
        };
        let cfg = MoshPluginConfig::default();

        let bad_host = MoshProfile {
            host: "-oProxyCommand=id".to_string(),
            ..MoshProfile::default()
        };
        build_mosh_argv_with_env(&bad_host, &cfg, &env).unwrap_err();

        let bad_server = MoshProfile {
            host: "good.host".to_string(),
            server_path: Some("/usr/bin/mosh-server; rm -rf /".to_string()),
            ..MoshProfile::default()
        };
        build_mosh_argv_with_env(&bad_server, &cfg, &env).unwrap_err();

        let bad_opt = MoshProfile {
            host: "good.host".to_string(),
            ssh_extra_options: vec!["ProxyCommand=sh -c evil".to_string()],
            ..MoshProfile::default()
        };
        build_mosh_argv_with_env(&bad_opt, &cfg, &env).unwrap_err();

        let bad_identity = MoshProfile {
            host: "good.host".to_string(),
            identity_file: Some("/tmp/key;whoami".to_string()),
            ..MoshProfile::default()
        };
        build_mosh_argv_with_env(&bad_identity, &cfg, &env).unwrap_err();

        let bad_jump = MoshProfile {
            host: "good.host".to_string(),
            proxy_jump: Some("bastion$(id)".to_string()),
            ..MoshProfile::default()
        };
        build_mosh_argv_with_env(&bad_jump, &cfg, &env).unwrap_err();

        let bad_user = MoshProfile {
            host: "good.host".to_string(),
            username: Some("root;id".to_string()),
            ..MoshProfile::default()
        };
        build_mosh_argv_with_env(&bad_user, &cfg, &env).unwrap_err();
    }

    #[test]
    fn normalizes_windows_identity_paths_for_wsl() {
        assert_eq!(
            normalize_identity_path_for_wsl(r"C:\Users\dev\.ssh\id_ed25519"),
            "/mnt/c/Users/dev/.ssh/id_ed25519"
        );
        assert_eq!(
            normalize_identity_path_for_wsl("~/.ssh/id_ed25519"),
            "~/.ssh/id_ed25519"
        );
    }
}
