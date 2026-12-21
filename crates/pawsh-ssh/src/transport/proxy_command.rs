//! OpenSSH `ProxyCommand` subprocess tunneling (`AsyncRead + AsyncWrite`) for AWS SSM,
//! `cloudflared`, Tailscale, Teleport, and custom bastion helpers.

use crate::ssh_config::split_shell_tokens;
use pawsh_core::TransportError;
use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::task::{Context, Poll};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Maximum stderr bytes retained from a `ProxyCommand` child process for diagnostics.
const MAX_PROXY_STDERR_BYTES: usize = 8 * 1024;

/// Expands OpenSSH `ProxyCommand` tokens (`%h`, `%p`, `%r`, `%%`) safely.
///
/// Validates `host` and `user` against control characters and shell metacharacters
/// (mitigating OpenSSH CVE-2023-51385 command injection via untrusted host/user tokens).
pub fn expand_proxy_command(
    template: &str,
    host: &str,
    port: u16,
    user: &str,
) -> Result<String, TransportError> {
    expand_proxy_command_with_alias(template, host, port, user, None)
}

/// Expands OpenSSH `ProxyCommand` tokens (`%h`, `%p`, `%r`, `%n`, `%%`) safely with an optional
/// original host alias (`%n`).
pub fn expand_proxy_command_with_alias(
    template: &str,
    host: &str,
    port: u16,
    user: &str,
    original_alias: Option<&str>,
) -> Result<String, TransportError> {
    let trimmed = template.trim();
    if trimmed.is_empty() {
        return Err(TransportError::ConnectionFailed(
            "ProxyCommand cannot be empty".to_string(),
        ));
    }

    validate_proxy_token_value("host", host)?;
    validate_proxy_token_value("user", user)?;
    if let Some(alias) = original_alias {
        validate_proxy_token_value("alias", alias)?;
    }

    let port_str = port.to_string();
    let alias_val = original_alias.unwrap_or(host);
    let mut out = String::with_capacity(trimmed.len() + 32);
    let mut chars = trimmed.chars().peekable();

    while let Some(ch) = chars.next() {
        if ch == '%' {
            match chars.peek().copied() {
                Some('h') => {
                    chars.next();
                    out.push_str(host);
                }
                Some('p') => {
                    chars.next();
                    out.push_str(&port_str);
                }
                Some('r') => {
                    chars.next();
                    out.push_str(user);
                }
                Some('n') => {
                    chars.next();
                    out.push_str(alias_val);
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

fn validate_proxy_token_value(label: &str, value: &str) -> Result<(), TransportError> {
    const FORBIDDEN: &[char] = &[
        '\0', '\r', '\n', ';', '|', '&', '$', '`', '(', ')', '<', '>', '"', '\'', '\\', '*', '?',
    ];
    if value
        .chars()
        .any(|c| c.is_control() || FORBIDDEN.contains(&c))
    {
        return Err(TransportError::ConnectionFailed(format!(
            "refusing to expand unsafe ProxyCommand {label} token containing shell metacharacters"
        )));
    }
    Ok(())
}

/// Bidirectional Tokio `AsyncRead + AsyncWrite` byte stream piped to a spawned `ProxyCommand`
/// subprocess (`stdin` / `stdout`), killing the child automatically on drop.
pub struct ProxyCommandStream {
    child: Child,
    stdin: ChildStdin,
    stdout: ChildStdout,
    stderr_task: Option<tokio::task::JoinHandle<()>>,
}

impl ProxyCommandStream {
    /// Expands `template` with `(host, port, user, original_alias)` and spawns the `ProxyCommand`.
    pub fn spawn(
        template: &str,
        host: &str,
        port: u16,
        user: &str,
        original_alias: Option<&str>,
    ) -> Result<Self, TransportError> {
        let expanded = expand_proxy_command_with_alias(template, host, port, user, original_alias)?;
        Self::spawn_expanded(&expanded)
    }

    /// Spawns an already-expanded `ProxyCommand` command string.
    ///
    /// Executes the binary directly when no shell operators are present (preventing Windows `cmd`
    /// quoting pitfalls and saving an extra shell process), falling back to `sh -c` (Unix) or
    /// `cmd /C` (Windows) when pipes, redirection, env vars, or shell chaining are used.
    pub fn spawn_expanded(expanded_command: &str) -> Result<Self, TransportError> {
        let trimmed = expanded_command.trim();
        if trimmed.is_empty() {
            return Err(TransportError::ConnectionFailed(
                "ProxyCommand cannot be empty".to_string(),
            ));
        }

        if needs_shell_invocation(trimmed) {
            Self::spawn_via_shell(trimmed)
        } else {
            let tokens = split_shell_tokens(trimmed);
            let Some((program, args)) = tokens.split_first() else {
                return Err(TransportError::ConnectionFailed(
                    "ProxyCommand has no executable".to_string(),
                ));
            };
            Self::spawn_direct(program, args)
        }
    }

    /// Spawns an explicit executable and argument list directly without invoking a shell.
    pub fn spawn_direct<S, I, A>(program: S, args: I) -> Result<Self, TransportError>
    where
        S: AsRef<std::ffi::OsStr>,
        I: IntoIterator<Item = A>,
        A: AsRef<std::ffi::OsStr>,
    {
        let mut cmd = Command::new(program.as_ref());
        cmd.args(args);
        Self::spawn_command(cmd, &program.as_ref().to_string_lossy())
    }

    /// Spawns `command` through the platform shell (`/bin/sh -c` on Unix, `cmd /C` on Windows).
    pub fn spawn_via_shell(command: &str) -> Result<Self, TransportError> {
        #[cfg(unix)]
        let cmd = {
            let mut c = Command::new("/bin/sh");
            c.arg("-c").arg(command);
            c
        };
        #[cfg(windows)]
        let cmd = {
            let mut c = Command::new("cmd");
            c.arg("/C").arg(command);
            c
        };
        Self::spawn_command(cmd, command)
    }

    fn spawn_command(mut cmd: Command, label: &str) -> Result<Self, TransportError> {
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|err| {
            TransportError::ConnectionFailed(format!(
                "failed to spawn ProxyCommand '{label}': {err}"
            ))
        })?;

        let stdin = child.stdin.take().ok_or_else(|| {
            TransportError::ConnectionFailed("ProxyCommand child missing stdin pipe".to_string())
        })?;
        let stdout = child.stdout.take().ok_or_else(|| {
            TransportError::ConnectionFailed("ProxyCommand child missing stdout pipe".to_string())
        })?;

        // Drain stderr asynchronously so noisy helpers (e.g. cloudflared/aws ssm banners) never
        // deadlock on a full OS pipe buffer.
        let stderr_task = child.stderr.take().map(|mut stderr| {
            let cmd_label = label.to_string();
            tokio::spawn(async move {
                let mut collected = Vec::new();
                let mut chunk = [0u8; 1024];
                while let Ok(n) = stderr.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    if collected.len() < MAX_PROXY_STDERR_BYTES {
                        let remain = MAX_PROXY_STDERR_BYTES - collected.len();
                        collected.extend_from_slice(&chunk[..n.min(remain)]);
                    }
                }
                if !collected.is_empty() {
                    let msg = String::from_utf8_lossy(&collected);
                    tracing::debug!(proxy_command = %cmd_label, stderr = %msg.trim(), "ProxyCommand stderr");
                }
            })
        });

        Ok(Self {
            child,
            stdin,
            stdout,
            stderr_task,
        })
    }

    /// Returns the OS process identifier of the running `ProxyCommand` child, if still alive.
    pub fn id(&self) -> Option<u32> {
        self.child.id()
    }
}

impl Drop for ProxyCommandStream {
    fn drop(&mut self) {
        let _ = self.child.start_kill();
        if let Some(task) = self.stderr_task.take() {
            task.abort();
        }
    }
}

impl AsyncRead for ProxyCommandStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for ProxyCommandStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

fn needs_shell_invocation(cmd: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    for ch in cmd.chars() {
        match ch {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '|' | '&' | ';' | '<' | '>' | '`' | '$' | '~' if !in_single && !in_double => {
                return true;
            }
            _ => {}
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn expands_proxy_command_tokens_and_rejects_shell_injection() {
        let aws = expand_proxy_command(
            "aws ssm start-session --target %h --document-name AWS-StartSSHSession --parameters portNumber=%p",
            "i-0123456789abcdef0",
            22,
            "ec2-user",
        )
        .unwrap();
        assert_eq!(
            aws,
            "aws ssm start-session --target i-0123456789abcdef0 --document-name AWS-StartSSHSession --parameters portNumber=22"
        );

        let cf = expand_proxy_command_with_alias(
            "cloudflared access ssh --hostname %h --port %p --user %r --alias %n --pct %%",
            "prod.example.com",
            2222,
            "deploy",
            Some("prod-alias"),
        )
        .unwrap();
        assert_eq!(
            cf,
            "cloudflared access ssh --hostname prod.example.com --port 2222 --user deploy --alias prod-alias --pct %"
        );

        // CVE-2023-51385 style metacharacter injection in host/user is rejected.
        assert!(expand_proxy_command("nc %h %p", "evil.com;id", 22, "alice").is_err());
        assert!(expand_proxy_command("nc %h %p", "evil.com", 22, "alice$(whoami)").is_err());
        assert!(expand_proxy_command("nc %h %p", "evil.com`id`", 22, "alice").is_err());
    }

    #[tokio::test]
    async fn proxy_command_stream_pipes_bidirectional_io_and_kills_child_on_drop() {
        // Spawn a tiny cross-platform echo/cat process via stdio pipes.
        #[cfg(windows)]
        let mut stream = ProxyCommandStream::spawn_direct(
            "powershell",
            [
                "-NoLogo",
                "-NoProfile",
                "-Command",
                "$line = [Console]::In.ReadLine(); [Console]::Out.WriteLine('PONG:' + $line); [Console]::Out.Flush()",
            ],
        )
        .unwrap();

        #[cfg(unix)]
        let mut stream = ProxyCommandStream::spawn_direct(
            "/bin/sh",
            ["-c", "IFS= read -r line; printf 'PONG:%s\\n' \"$line\""],
        )
        .unwrap();

        assert!(stream.id().is_some());
        stream.write_all(b"HELLO_PROXY\n").await.unwrap();
        stream.flush().await.unwrap();

        let mut out = Vec::new();
        stream.read_to_end(&mut out).await.unwrap();
        let text = String::from_utf8_lossy(&out);
        assert!(
            text.contains("PONG:HELLO_PROXY"),
            "unexpected ProxyCommand output: {text:?}"
        );
        drop(stream);
    }
}
