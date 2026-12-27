//! Safe, injection-free direct-argv command builder for `docker`, `podman`, and `kubectl`
//! interactive `exec` and streaming `logs` sessions.

use crate::model::{ContainerSessionMode, ContainerTargetSpec, ContainersPluginConfig};
use pawsh_core::TransportError;

/// Validated executable + direct argument vector passed straight to `portable-pty`
/// (never concatenated into a host shell command line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainerCommandSpec {
    pub program: String,
    pub args: Vec<String>,
    pub display_command: String,
}

/// Validates a container/pod/namespace/context identifier against control characters,
/// shell metacharacters, and leading-dash CLI option injection.
pub fn validate_identifier(field: &str, value: &str) -> Result<String, TransportError> {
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
                '\0' | ';' | '&' | '|' | '`' | '$' | '\'' | '"' | '<' | '>' | '(' | ')'
            )
    }) {
        return Err(TransportError::ConnectionFailed(format!(
            "{field} '{trimmed}' contains invalid whitespace, control, or shell characters"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validates an optional container user specifier (`user`, `uid`, `user:group`, `uid:gid`).
pub fn validate_user_spec(value: &str) -> Result<String, TransportError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(TransportError::ConnectionFailed(
            "container user must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
    {
        return Err(TransportError::ConnectionFailed(format!(
            "invalid container user '{trimmed}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// Validates a container shell executable path or name (e.g. `/bin/bash`, `/bin/sh`, `ash`).
pub fn validate_shell_path(value: &str) -> Result<String, TransportError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(TransportError::ConnectionFailed(
            "shell path must not be empty".to_string(),
        ));
    }
    if trimmed.starts_with('-')
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
    {
        return Err(TransportError::ConnectionFailed(format!(
            "invalid container shell '{trimmed}'"
        )));
    }
    Ok(trimmed.to_string())
}

/// POSIX `/bin/sh` preamble executed before `exec`-ing a container shell so `less`,
/// `git diff`, `git log`, and `vim` render UTF-8 directly instead of escaping bytes as
/// `<E6><B7><BB>`, even inside minimal container images whose default locale is `C` / `POSIX`.
const CONTAINER_UTF8_BOOTSTRAP: &str = concat!(
    "export TERM=\"${TERM:-xterm-256color}\" COLORTERM=\"${COLORTERM:-truecolor}\"; ",
    "case \"${LESSCHARSET:-}\" in [Uu][Tt][Ff]-8|[Uu][Tt][Ff]8) ;; *) export LESSCHARSET=utf-8 ;; esac; ",
    "case \"${LC_ALL:-${LC_CTYPE:-${LANG:-}}}\" in ",
    "?*.[Uu][Tt][Ff]-8*|?*.[Uu][Tt][Ff]8*) ;; ",
    "*) _l=\"\"; _f=\"\"; ",
    "if command -v locale >/dev/null 2>&1; then ",
    "for _c in $(locale -a 2>/dev/null); do case \"$_c\" in ",
    "[Ee][Nn]_[Uu][Ss].[Uu][Tt][Ff]-8|[Ee][Nn]_[Uu][Ss].[Uu][Tt][Ff]8) _l=\"$_c\"; break ;; ",
    "[Cc].[Uu][Tt][Ff]-8|[Cc].[Uu][Tt][Ff]8) [ -z \"$_l\" ] && _l=\"$_c\" ;; ",
    "?*.[Uu][Tt][Ff]-8|?*.[Uu][Tt][Ff]8) [ -z \"$_f\" ] && _f=\"$_c\" ;; ",
    "esac; done; fi; ",
    "_l=\"${_l:-$_f}\"; ",
    "if [ -n \"$_l\" ]; then unset LC_ALL LC_CTYPE; export LANG=\"$_l\"; fi ;; ",
    "esac; "
);

/// Builds the inside-container shell argv.
///
/// Always initializes UTF-8 `LESSCHARSET` and an installed UTF-8 `LANG` (when unset or non-UTF-8)
/// via POSIX `/bin/sh -c` with strictly **positional** parameters (`$1`, `$2`) — zero string
/// interpolation — so containers without `bash` (e.g. Alpine) fall back seamlessly and `git diff`
/// / `git log` / `less` / `vim` render non-ASCII characters directly.
fn build_shell_argv(primary: &str, fallback: Option<&str>) -> Vec<String> {
    match fallback {
        Some(fb) if !fb.is_empty() && fb != primary => vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!(
                "{CONTAINER_UTF8_BOOTSTRAP}if [ -x \"$1\" ]; then exec \"$1\"; else exec \"$2\"; fi"
            ),
            "_".to_string(),
            primary.to_string(),
            fb.to_string(),
        ],
        _ => vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            format!("{CONTAINER_UTF8_BOOTSTRAP}exec \"$1\""),
            "_".to_string(),
            primary.to_string(),
        ],
    }
}

/// Builds a validated direct-argv [`ContainerCommandSpec`] for `spec` and `config`.
pub fn build_container_command(
    spec: &ContainerTargetSpec,
    config: &ContainersPluginConfig,
) -> Result<ContainerCommandSpec, TransportError> {
    match spec {
        ContainerTargetSpec::Container {
            runtime,
            container_id,
            container_name,
            mode,
            shell,
            fallback_shell,
            user,
            tail_lines,
            follow,
            timestamps,
            ..
        } => {
            let program = config.binary_for_runtime(*runtime).to_string();
            if program.is_empty() {
                return Err(TransportError::ConnectionFailed(format!(
                    "{} binary path is empty",
                    runtime.display_name()
                )));
            }
            let target_raw = if container_id.trim().is_empty() {
                container_name.as_str()
            } else {
                container_id.as_str()
            };
            let target = validate_identifier("container", target_raw)?;

            let mut args = Vec::new();
            match mode {
                ContainerSessionMode::Exec => {
                    args.push("exec".to_string());
                    args.push("-it".to_string());
                    args.push("-e".to_string());
                    args.push("TERM=xterm-256color".to_string());
                    args.push("-e".to_string());
                    args.push("COLORTERM=truecolor".to_string());
                    args.push("-e".to_string());
                    args.push(format!("LESSCHARSET={}", pawsh_core::DEFAULT_LESSCHARSET));
                    if let Some(u) = user.as_deref().filter(|s| !s.trim().is_empty()) {
                        let valid_user = validate_user_spec(u)?;
                        args.push("-u".to_string());
                        args.push(valid_user);
                    }
                    args.push(target);

                    let primary = validate_shell_path(
                        shell.as_deref().unwrap_or(config.default_shell.as_str()),
                    )?;
                    let fallback = match fallback_shell.as_deref() {
                        Some(fb) if !fb.trim().is_empty() => Some(validate_shell_path(fb)?),
                        None if shell.is_none() => {
                            Some(validate_shell_path(config.fallback_shell.as_str())?)
                        }
                        _ => None,
                    };
                    args.extend(build_shell_argv(&primary, fallback.as_deref()));
                }
                ContainerSessionMode::Logs => {
                    args.push("logs".to_string());
                    if *follow {
                        args.push("-f".to_string());
                    }
                    args.push("--tail".to_string());
                    args.push((*tail_lines).clamp(1, 50_000).to_string());
                    if *timestamps {
                        args.push("--timestamps".to_string());
                    }
                    args.push(target);
                }
            }

            let display_command = format_display_command(&program, &args);
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
        ContainerTargetSpec::Kubernetes {
            context,
            namespace,
            pod,
            container,
            mode,
            shell,
            fallback_shell,
            tail_lines,
            follow,
            timestamps,
            ..
        } => {
            let program = config.kubectl_binary.trim().to_string();
            if program.is_empty() {
                return Err(TransportError::ConnectionFailed(
                    "kubectl binary path is empty".to_string(),
                ));
            }
            let valid_ns = validate_identifier("namespace", namespace)?;
            let valid_pod = validate_identifier("pod", pod)?;

            let mut args = Vec::new();
            if let Some(ctx) = context.as_deref().filter(|s| !s.trim().is_empty()) {
                let valid_ctx = validate_identifier("context", ctx)?;
                args.push("--context".to_string());
                args.push(valid_ctx);
            }
            args.push("-n".to_string());
            args.push(valid_ns);

            match mode {
                ContainerSessionMode::Exec => {
                    args.push("exec".to_string());
                    args.push("-it".to_string());
                    args.push(valid_pod);
                    if let Some(c) = container.as_deref().filter(|s| !s.trim().is_empty()) {
                        let valid_c = validate_identifier("container", c)?;
                        args.push("-c".to_string());
                        args.push(valid_c);
                    }
                    args.push("--".to_string());

                    let primary = validate_shell_path(
                        shell.as_deref().unwrap_or(config.default_shell.as_str()),
                    )?;
                    let fallback = match fallback_shell.as_deref() {
                        Some(fb) if !fb.trim().is_empty() => Some(validate_shell_path(fb)?),
                        None if shell.is_none() => {
                            Some(validate_shell_path(config.fallback_shell.as_str())?)
                        }
                        _ => None,
                    };
                    args.extend(build_shell_argv(&primary, fallback.as_deref()));
                }
                ContainerSessionMode::Logs => {
                    args.push("logs".to_string());
                    if *follow {
                        args.push("-f".to_string());
                    }
                    args.push("--tail".to_string());
                    args.push((*tail_lines).clamp(1, 50_000).to_string());
                    if *timestamps {
                        args.push("--timestamps".to_string());
                    }
                    if let Some(c) = container.as_deref().filter(|s| !s.trim().is_empty()) {
                        let valid_c = validate_identifier("container", c)?;
                        args.push("-c".to_string());
                        args.push(valid_c);
                    }
                    args.push(valid_pod);
                }
            }

            let display_command = format_display_command(&program, &args);
            Ok(ContainerCommandSpec {
                program,
                args,
                display_command,
            })
        }
    }
}

fn format_display_command(program: &str, args: &[String]) -> String {
    let mut parts = Vec::with_capacity(args.len() + 1);
    parts.push(program.to_string());
    for arg in args {
        if arg.contains(' ') {
            parts.push(format!("'{arg}'"));
        } else {
            parts.push(arg.clone());
        }
    }
    parts.join(" ")
}

/// Safely quotes a single POSIX shell argument.
///
/// Simple ASCII tokens composed of `[a-zA-Z0-9/._-:@]` pass through unquoted; everything else
/// is wrapped in single quotes with embedded `'` escaped as `'\''`.
pub fn shell_quote_posix(arg: &str) -> String {
    if !arg.is_empty()
        && arg.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-' | b':' | b'@')
        })
    {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('\'');
    for ch in arg.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

/// Normalizes a configured CLI binary name for execution on a **remote** POSIX host.
///
/// Drops local absolute/relative paths (`/` or `\`), drive prefixes (`:`), Windows executable
/// extensions (`.exe`, `.cmd`, `.bat`), and invalid shell names, falling back to `default_name`.
pub fn remote_binary_name(configured: &str, default_name: &str) -> String {
    let trimmed = configured.trim();
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.contains('/')
        || trimmed.contains(':')
    {
        return default_name.to_string();
    }
    if std::path::Path::new(trimmed)
        .extension()
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("exe")
                || ext.eq_ignore_ascii_case("cmd")
                || ext.eq_ignore_ascii_case("bat")
        })
    {
        return default_name.to_string();
    }
    match validate_shell_path(trimmed) {
        Ok(valid) => valid,
        Err(_) => default_name.to_string(),
    }
}

/// Builds a validated, single-line POSIX remote shell command suitable for SSH `exec` channels.
///
/// Augments `PATH` with common container CLI install locations (`/usr/local/bin`,
/// `/opt/homebrew/bin`, `/snap/bin`, `$HOME/.local/bin`) and uses `exec "$@"` with strictly
/// POSIX-quoted positional arguments so no shell interpolation can occur.
pub fn build_remote_shell_command(
    spec: &ContainerTargetSpec,
    config: &ContainersPluginConfig,
) -> Result<String, TransportError> {
    let mut remote_cfg = config.clone();
    remote_cfg.docker_binary = remote_binary_name(&config.docker_binary, "docker");
    remote_cfg.podman_binary = remote_binary_name(&config.podman_binary, "podman");
    remote_cfg.nerdctl_binary = remote_binary_name(&config.nerdctl_binary, "nerdctl");
    remote_cfg.kubectl_binary = remote_binary_name(&config.kubectl_binary, "kubectl");

    let cmd = build_container_command(spec, &remote_cfg)?;
    let valid_program = validate_shell_path(&cmd.program)?;

    let mut line = String::from(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; exec \"$@\"' _ ",
    );
    line.push_str(&shell_quote_posix(&valid_program));
    for arg in &cmd.args {
        line.push(' ');
        line.push_str(&shell_quote_posix(arg));
    }
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ContainerRuntime;

    #[test]
    fn builds_safe_docker_and_podman_exec_and_logs_argv() {
        let cfg = ContainersPluginConfig::default();

        let exec_spec = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "a1b2c3d4e5f6".to_string(),
            container_name: "web".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/bash".to_string()),
            fallback_shell: Some("/bin/sh".to_string()),
            user: Some("1000:1000".to_string()),
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let cmd = build_container_command(&exec_spec, &cfg).unwrap();
        assert_eq!(cmd.program, "docker");
        assert_eq!(
            &cmd.args[..12],
            &[
                "exec",
                "-it",
                "-e",
                "TERM=xterm-256color",
                "-e",
                "COLORTERM=truecolor",
                "-e",
                "LESSCHARSET=utf-8",
                "-u",
                "1000:1000",
                "a1b2c3d4e5f6",
                "/bin/sh",
            ]
        );
        assert_eq!(cmd.args[12], "-c");
        assert!(cmd.args[13].contains("export LESSCHARSET=utf-8"));
        assert!(cmd.args[13].ends_with("if [ -x \"$1\" ]; then exec \"$1\"; else exec \"$2\"; fi"));
        assert_eq!(&cmd.args[14..], &["_", "/bin/bash", "/bin/sh"]);

        let direct_sh = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Podman,
            container_id: "alpine-box".to_string(),
            container_name: "alpine-box".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: Some("/bin/sh".to_string()),
            user: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let cmd_sh = build_container_command(&direct_sh, &cfg).unwrap();
        assert_eq!(cmd_sh.program, "podman");
        assert_eq!(
            &cmd_sh.args[..10],
            &[
                "exec",
                "-it",
                "-e",
                "TERM=xterm-256color",
                "-e",
                "COLORTERM=truecolor",
                "-e",
                "LESSCHARSET=utf-8",
                "alpine-box",
                "/bin/sh",
            ]
        );
        assert_eq!(cmd_sh.args[10], "-c");
        assert!(cmd_sh.args[11].contains("export LESSCHARSET=utf-8"));
        assert!(cmd_sh.args[11].ends_with("exec \"$1\""));
        assert_eq!(&cmd_sh.args[12..], &["_", "/bin/sh"]);

        let logs_spec = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "my-api".to_string(),
            container_name: "my-api".to_string(),
            mode: ContainerSessionMode::Logs,
            shell: None,
            fallback_shell: None,
            user: None,
            tail_lines: 350,
            follow: true,
            timestamps: true,
            remote_session_id: None,
            remote_label: None,
        };
        let cmd_logs = build_container_command(&logs_spec, &cfg).unwrap();
        assert_eq!(
            cmd_logs.args,
            vec!["logs", "-f", "--tail", "350", "--timestamps", "my-api"]
        );
    }

    #[test]
    fn builds_safe_kubectl_exec_and_logs_argv() {
        let cfg = ContainersPluginConfig::default();

        let k8s_exec = ContainerTargetSpec::Kubernetes {
            context: Some("prod-eks".to_string()),
            namespace: "payments".to_string(),
            pod: "api-0".to_string(),
            container: Some("app".to_string()),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let cmd = build_container_command(&k8s_exec, &cfg).unwrap();
        assert_eq!(cmd.program, "kubectl");
        assert_eq!(
            &cmd.args[..11],
            &[
                "--context",
                "prod-eks",
                "-n",
                "payments",
                "exec",
                "-it",
                "api-0",
                "-c",
                "app",
                "--",
                "/bin/sh",
            ]
        );
        assert_eq!(cmd.args[11], "-c");
        assert!(cmd.args[12].contains("export LESSCHARSET=utf-8"));
        assert!(cmd.args[12].ends_with("exec \"$1\""));
        assert_eq!(&cmd.args[13..], &["_", "/bin/sh"]);

        let k8s_logs = ContainerTargetSpec::Kubernetes {
            context: None,
            namespace: "default".to_string(),
            pod: "worker-1".to_string(),
            container: Some("sidecar".to_string()),
            mode: ContainerSessionMode::Logs,
            shell: None,
            fallback_shell: None,
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let cmd_logs = build_container_command(&k8s_logs, &cfg).unwrap();
        assert_eq!(
            cmd_logs.args,
            vec![
                "-n", "default", "logs", "-f", "--tail", "100", "-c", "sidecar", "worker-1"
            ]
        );
    }

    #[test]
    fn rejects_option_and_control_character_injection() {
        let cfg = ContainersPluginConfig::default();

        let bad_flag = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "--privileged".to_string(),
            container_name: "--privileged".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            user: None,
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        build_container_command(&bad_flag, &cfg).unwrap_err();

        let bad_newline = ContainerTargetSpec::Kubernetes {
            context: Some("ctx;rm -rf /".to_string()),
            namespace: "default".to_string(),
            pod: "pod-1".to_string(),
            container: None,
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        build_container_command(&bad_newline, &cfg).unwrap_err();

        let bad_shell = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "web-1".to_string(),
            container_name: "web-1".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh;id".to_string()),
            fallback_shell: None,
            user: None,
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        build_container_command(&bad_shell, &cfg).unwrap_err();

        let bad_user = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "web-1".to_string(),
            container_name: "web-1".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            user: Some("root;id".to_string()),
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        build_container_command(&bad_user, &cfg).unwrap_err();

        let bad_pod_subshell = ContainerTargetSpec::Kubernetes {
            context: None,
            namespace: "default".to_string(),
            pod: "$(whoami)".to_string(),
            container: None,
            mode: ContainerSessionMode::Logs,
            shell: None,
            fallback_shell: None,
            tail_lines: 50,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        build_container_command(&bad_pod_subshell, &cfg).unwrap_err();
    }

    #[test]
    fn builds_safe_remote_shell_command_and_sanitizes_local_windows_paths() {
        let cfg = ContainersPluginConfig {
            docker_binary: r"C:\Program Files\Docker\docker.exe".to_string(),
            podman_binary: "/opt/local/podman".to_string(),
            kubectl_binary: "kubectl.exe".to_string(),
            ..ContainersPluginConfig::default()
        };
        assert_eq!(remote_binary_name(&cfg.docker_binary, "docker"), "docker");
        assert_eq!(remote_binary_name(&cfg.podman_binary, "podman"), "podman");
        assert_eq!(
            remote_binary_name(&cfg.kubectl_binary, "kubectl"),
            "kubectl"
        );
        assert_eq!(remote_binary_name("nerdctl", "docker"), "nerdctl");
        assert_eq!(remote_binary_name("docker;id", "docker"), "docker");

        assert_eq!(shell_quote_posix("web-1"), "web-1");
        assert_eq!(shell_quote_posix("a'b"), "'a'\\''b'");

        let spec = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "a1b2c3".to_string(),
            container_name: "web".to_string(),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/bash".to_string()),
            fallback_shell: Some("/bin/sh".to_string()),
            user: None,
            tail_lines: 200,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let remote_cmd = build_remote_shell_command(&spec, &cfg).unwrap();
        assert!(remote_cmd.starts_with("sh -c 'PATH="));
        assert!(remote_cmd.contains(
            " _ docker exec -it -e 'TERM=xterm-256color' -e 'COLORTERM=truecolor' -e 'LESSCHARSET=utf-8' a1b2c3 /bin/sh -c "
        ));
        assert!(remote_cmd.contains("export LESSCHARSET=utf-8"));
        assert!(remote_cmd.contains(" _ /bin/bash /bin/sh"));

        let bad_spec = ContainerTargetSpec::Container {
            runtime: ContainerRuntime::Docker,
            container_id: "web$(id)".to_string(),
            container_name: "web".to_string(),
            mode: ContainerSessionMode::Logs,
            shell: None,
            fallback_shell: None,
            user: None,
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        build_remote_shell_command(&bad_spec, &cfg).unwrap_err();
    }
}
