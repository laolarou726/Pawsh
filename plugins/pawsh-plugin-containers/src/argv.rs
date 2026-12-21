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

/// Builds the inside-container shell argv.
///
/// When `fallback` differs from `primary`, uses POSIX `/bin/sh -c` with strictly **positional**
/// parameters (`$1`, `$2`) — zero string interpolation — so containers without `bash` (e.g. Alpine)
/// seamlessly fall back to `/bin/sh`.
fn build_shell_argv(primary: &str, fallback: Option<&str>) -> Vec<String> {
    match fallback {
        Some(fb) if !fb.is_empty() && fb != primary => vec![
            "/bin/sh".to_string(),
            "-c".to_string(),
            "if [ -x \"$1\" ]; then exec \"$1\"; else exec \"$2\"; fi".to_string(),
            "_".to_string(),
            primary.to_string(),
            fb.to_string(),
        ],
        _ => vec![primary.to_string()],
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
        };
        let cmd = build_container_command(&exec_spec, &cfg).unwrap();
        assert_eq!(cmd.program, "docker");
        assert_eq!(
            cmd.args,
            vec![
                "exec",
                "-it",
                "-u",
                "1000:1000",
                "a1b2c3d4e5f6",
                "/bin/sh",
                "-c",
                "if [ -x \"$1\" ]; then exec \"$1\"; else exec \"$2\"; fi",
                "_",
                "/bin/bash",
                "/bin/sh",
            ]
        );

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
        };
        let cmd_sh = build_container_command(&direct_sh, &cfg).unwrap();
        assert_eq!(cmd_sh.program, "podman");
        assert_eq!(cmd_sh.args, vec!["exec", "-it", "alpine-box", "/bin/sh"]);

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
        };
        let cmd = build_container_command(&k8s_exec, &cfg).unwrap();
        assert_eq!(cmd.program, "kubectl");
        assert_eq!(
            cmd.args,
            vec![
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
                "/bin/sh"
            ]
        );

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
        };
        assert!(build_container_command(&bad_flag, &cfg).is_err());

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
        };
        assert!(build_container_command(&bad_newline, &cfg).is_err());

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
        };
        assert!(build_container_command(&bad_shell, &cfg).is_err());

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
        };
        assert!(build_container_command(&bad_user, &cfg).is_err());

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
        };
        assert!(build_container_command(&bad_pod_subshell, &cfg).is_err());
    }
}
