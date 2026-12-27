//! Server-side remote archive & extract operations (`tar.gz` / `zip`) over multiplexed SSH `exec`.
//!
//! Every remote path and entry name is escaped with strict POSIX single-quote quoting
//! ([`escape_posix_arg`]) so filenames containing spaces, quotes, shell metacharacters, or
//! command substitutions (`$(...)`, `` `...` ``, `; rm -rf /`) can NEVER cause command injection.

use crate::sftp::{SftpClient, SftpError, join_remote_path, validate_sftp_entry_name};
use std::time::Duration;

/// Default bounded timeout for server-side archive compression and extraction (2 minutes).
pub const DEFAULT_ARCHIVE_TIMEOUT: Duration = Duration::from_secs(120);

/// Minimum allowed archive operation timeout.
const MIN_ARCHIVE_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum allowed archive operation timeout.
const MAX_ARCHIVE_TIMEOUT: Duration = Duration::from_secs(600);

/// Supported server-side archive formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ArchiveFormat {
    /// Gzip-compressed POSIX tar archive (`.tar.gz` / `.tgz`).
    TarGz,
    /// Standard ZIP archive (`.zip`).
    Zip,
}

impl ArchiveFormat {
    /// Default file extension including leading dot.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::TarGz => ".tar.gz",
            Self::Zip => ".zip",
        }
    }

    /// Ensures `name` ends with this format's canonical extension without duplicating it.
    pub fn ensure_extension(self, name: &str) -> String {
        let trimmed = name.trim();
        let lower = trimmed.to_ascii_lowercase();
        match self {
            Self::TarGz
                if lower.ends_with(".tar.gz")
                    || std::path::Path::new(trimmed)
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("tgz")) =>
            {
                trimmed.to_string()
            }
            Self::Zip
                if std::path::Path::new(trimmed)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("zip")) =>
            {
                trimmed.to_string()
            }
            _ => format!("{trimmed}{}", self.extension()),
        }
    }
}

/// Detects whether `path` is a supported server-side extractable archive (`.tar.gz`, `.tgz`, `.zip`).
pub fn detect_archive_format(path: &str) -> Option<ArchiveFormat> {
    let trimmed = path.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.ends_with(".tar.gz")
        || std::path::Path::new(trimmed)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("tgz"))
    {
        Some(ArchiveFormat::TarGz)
    } else if std::path::Path::new(trimmed)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip"))
    {
        Some(ArchiveFormat::Zip)
    } else {
        None
    }
}

/// Result returned by server-side archive creation or extraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveOpOutcome {
    pub format: ArchiveFormat,
    /// Full remote path of the created archive (for compress) or extraction directory (for extract).
    pub target_path: String,
    pub stdout: String,
    pub stderr: String,
}

/// Strictly escapes an arbitrary string as a single POSIX shell word using single quotes.
///
/// Inside single quotes in POSIX `sh`, NO character is special except `'` itself, which is closed,
/// escaped as `\'`, and re-opened (`'\''`). Rejects strings containing NUL (`\0`) bytes.
pub fn escape_posix_arg(arg: &str) -> Result<String, SftpError> {
    if arg.as_bytes().contains(&0) {
        return Err(SftpError::Protocol(
            "unsafe remote path rejected: contains NUL byte".to_string(),
        ));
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
    Ok(out)
}

fn validate_non_empty_remote_path(path: &str, label: &str) -> Result<String, SftpError> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(SftpError::Protocol(format!("{label} cannot be empty")));
    }
    if trimmed.as_bytes().contains(&0) {
        return Err(SftpError::Protocol(format!(
            "{label} contains forbidden NUL byte"
        )));
    }
    Ok(trimmed.to_string())
}

/// Builds a strictly POSIX-escaped remote shell command to compress `entry_names` inside
/// `working_dir` into `archive_name` using `tar -czf` or `zip -r`.
pub fn build_compress_command(
    format: ArchiveFormat,
    working_dir: &str,
    archive_name: &str,
    entry_names: &[String],
) -> Result<(String, String), SftpError> {
    let dir = validate_non_empty_remote_path(working_dir, "working directory")?;
    let clean_archive_name = format.ensure_extension(archive_name);
    validate_sftp_entry_name(&clean_archive_name)?;
    if entry_names.is_empty() {
        return Err(SftpError::Protocol(
            "select at least one remote file or folder to archive".to_string(),
        ));
    }

    let archive_full_path = join_remote_path(&dir, &clean_archive_name);
    let quoted_dir = escape_posix_arg(&dir)?;
    let quoted_archive = escape_posix_arg(&archive_full_path)?;

    let mut quoted_entries = Vec::with_capacity(entry_names.len());
    for entry in entry_names {
        validate_sftp_entry_name(entry)?;
        // Prefix with `./` so filenames starting with `-` can never be parsed as flags even on
        // minimal BusyBox/BSD implementations that vary in `--` handling.
        let safe_rel = format!("./{entry}");
        quoted_entries.push(escape_posix_arg(&safe_rel)?);
    }
    let entries_joined = quoted_entries.join(" ");

    let cmd = match format {
        ArchiveFormat::TarGz => format!(
            "if ! command -v tar >/dev/null 2>&1; then echo 'tar command is not installed on the remote server' >&2; exit 127; fi; cd -- {quoted_dir} && tar -czf {quoted_archive} -- {entries_joined}"
        ),
        ArchiveFormat::Zip => format!(
            "if ! command -v zip >/dev/null 2>&1; then echo 'zip command is not installed on the remote server' >&2; exit 127; fi; cd -- {quoted_dir} && zip -rq {quoted_archive} -- {entries_joined}"
        ),
    };

    Ok((cmd, archive_full_path))
}

/// Builds a strictly POSIX-escaped remote shell command to extract `archive_path` into
/// `destination_dir` using `tar -xzf` or `unzip`.
pub fn build_extract_command(
    format: ArchiveFormat,
    archive_path: &str,
    destination_dir: &str,
) -> Result<String, SftpError> {
    let archive = validate_non_empty_remote_path(archive_path, "archive path")?;
    let dest = validate_non_empty_remote_path(destination_dir, "destination directory")?;

    let quoted_archive = escape_posix_arg(&archive)?;
    let quoted_dest = escape_posix_arg(&dest)?;

    let cmd = match format {
        ArchiveFormat::TarGz => format!(
            "if ! command -v tar >/dev/null 2>&1; then echo 'tar command is not installed on the remote server' >&2; exit 127; fi; mkdir -p -- {quoted_dest} && tar -xzf {quoted_archive} -C {quoted_dest}"
        ),
        ArchiveFormat::Zip => format!(
            "if ! command -v unzip >/dev/null 2>&1; then echo 'unzip command is not installed on the remote server' >&2; exit 127; fi; mkdir -p -- {quoted_dest} && unzip -o -q {quoted_archive} -d {quoted_dest}"
        ),
    };

    Ok(cmd)
}

fn clamp_archive_timeout(timeout: Duration) -> Duration {
    timeout.clamp(MIN_ARCHIVE_TIMEOUT, MAX_ARCHIVE_TIMEOUT)
}

fn check_archive_exec_output(
    op_label: &str,
    out: &crate::session::ExecOutput,
) -> Result<(String, String), SftpError> {
    let stdout = out.stdout_lossy().trim().to_string();
    let stderr = out.stderr_lossy().trim().to_string();
    match out.exit_status {
        Some(0) => Ok((stdout, stderr)),
        Some(exit_code) => {
            let detail = if stderr.is_empty() {
                if stdout.is_empty() {
                    format!("remote {op_label} command exited with status {exit_code}")
                } else {
                    stdout
                }
            } else {
                stderr
            };
            Err(SftpError::Protocol(detail))
        }
        None => {
            let detail = if stderr.is_empty() {
                format!(
                    "remote {op_label} command terminated without an exit status (signal or interrupted channel)"
                )
            } else {
                format!("remote {op_label} command terminated without an exit status: {stderr}")
            };
            Err(SftpError::Protocol(detail))
        }
    }
}

impl SftpClient {
    /// Compresses `entry_names` inside `working_dir` into `archive_name` directly on the remote
    /// server via a multiplexed SSH `exec` channel (no download/re-upload required).
    pub async fn compress_remote(
        &self,
        format: ArchiveFormat,
        working_dir: &str,
        archive_name: &str,
        entry_names: &[String],
        timeout: Option<Duration>,
    ) -> Result<ArchiveOpOutcome, SftpError> {
        let Some(live) = self.live_session() else {
            return Err(SftpError::Protocol(
                "SSH exec channel is unavailable for server-side archive creation".to_string(),
            ));
        };
        let (cmd, archive_full_path) =
            build_compress_command(format, working_dir, archive_name, entry_names)?;
        let effective_timeout = clamp_archive_timeout(timeout.unwrap_or(DEFAULT_ARCHIVE_TIMEOUT));
        let out = live.exec_oneshot(&cmd, effective_timeout).await?;
        let (stdout, stderr) = check_archive_exec_output("archive", &out)?;
        Ok(ArchiveOpOutcome {
            format,
            target_path: archive_full_path,
            stdout,
            stderr,
        })
    }

    /// Extracts a remote `.tar.gz`/`.tgz`/`.zip` archive directly on the server into
    /// `destination_dir` via a multiplexed SSH `exec` channel.
    pub async fn extract_remote(
        &self,
        archive_path: &str,
        destination_dir: &str,
        format_override: Option<ArchiveFormat>,
        timeout: Option<Duration>,
    ) -> Result<ArchiveOpOutcome, SftpError> {
        let Some(live) = self.live_session() else {
            return Err(SftpError::Protocol(
                "SSH exec channel is unavailable for server-side archive extraction".to_string(),
            ));
        };
        let format = format_override
            .or_else(|| detect_archive_format(archive_path))
            .ok_or_else(|| {
                SftpError::Protocol(format!(
                    "unsupported archive format for '{archive_path}' (expected .tar.gz, .tgz, or .zip)"
                ))
            })?;
        let cmd = build_extract_command(format, archive_path, destination_dir)?;
        let effective_timeout = clamp_archive_timeout(timeout.unwrap_or(DEFAULT_ARCHIVE_TIMEOUT));
        let out = live.exec_oneshot(&cmd, effective_timeout).await?;
        let (stdout, stderr) = check_archive_exec_output("extract", &out)?;
        Ok(ArchiveOpOutcome {
            format,
            target_path: destination_dir.trim().to_string(),
            stdout,
            stderr,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_shell_escaping_neutralizes_injection_payloads() {
        let cases = [
            ("simple.txt", "'simple.txt'"),
            ("my file (1).tar.gz", "'my file (1).tar.gz'"),
            ("a'b'c", "'a'\\''b'\\''c'"),
            ("$(id)", "'$(id)'"),
            ("`whoami`", "'`whoami`'"),
            ("; rm -rf /", "'; rm -rf /'"),
            ("foo | cat /etc/passwd", "'foo | cat /etc/passwd'"),
            ("line1\nline2", "'line1\nline2'"),
            ("-rf", "'-rf'"),
            ("$HOME/\"quoted\"", "'$HOME/\"quoted\"'"),
        ];
        for (raw, expected) in cases {
            assert_eq!(escape_posix_arg(raw).unwrap(), expected);
        }

        // NUL bytes must always be rejected.
        escape_posix_arg("bad\0name").unwrap_err();
    }

    #[test]
    fn compress_and_extract_command_builders_escape_hostile_names_and_reject_traversal() {
        let hostile_dir = "/srv/my'dir $(id); rm -rf /";
        let hostile_entry = "report $(whoami) 'v1' ; touch pwn.txt";
        let (tar_cmd, archive_path) = build_compress_command(
            ArchiveFormat::TarGz,
            hostile_dir,
            "backup",
            &[hostile_entry.to_string(), "-leading-dash.log".to_string()],
        )
        .unwrap();
        assert_eq!(
            archive_path,
            "/srv/my'dir $(id); rm -rf //backup.tar.gz".replace("//", "/")
        );
        assert!(tar_cmd.contains("tar -czf"));
        assert!(tar_cmd.contains("'./report $(whoami) '\\''v1'\\'' ; touch pwn.txt'"));
        assert!(tar_cmd.contains("'./-leading-dash.log'"));
        // Verify single-quote shell parsing of the produced entry token yields exact literal name
        // (no unquoted command substitution or semicolon execution).
        assert!(!tar_cmd.contains("rm -rf / &&"));

        let (zip_cmd, zip_path) = build_compress_command(
            ArchiveFormat::Zip,
            "/tmp/work",
            "bundle.zip",
            &["file with spaces.txt".to_string()],
        )
        .unwrap();
        assert_eq!(zip_path, "/tmp/work/bundle.zip");
        assert!(zip_cmd.contains("zip -rq '/tmp/work/bundle.zip' -- './file with spaces.txt'"));

        // Path traversal or empty entries must be rejected.
        build_compress_command(
            ArchiveFormat::TarGz,
            "/tmp",
            "ok.tar.gz",
            &["../escape".to_string()],
        )
        .unwrap_err();
        build_compress_command(
            ArchiveFormat::TarGz,
            "/tmp",
            "bad/name.tar.gz",
            &["a".into()],
        )
        .unwrap_err();
        build_compress_command(ArchiveFormat::TarGz, "/tmp", "empty.tar.gz", &[]).unwrap_err();

        // Extract commands
        let extract_tar = build_extract_command(
            ArchiveFormat::TarGz,
            "/srv/$(id)/a'b.tgz",
            "/srv/out ; rm -rf /",
        )
        .unwrap();
        assert!(extract_tar.contains("tar -xzf '/srv/$(id)/a'\\''b.tgz' -C '/srv/out ; rm -rf /'"));

        let extract_zip =
            build_extract_command(ArchiveFormat::Zip, "/srv/release.zip", "/srv/dest").unwrap();
        assert!(extract_zip.contains("unzip -o -q '/srv/release.zip' -d '/srv/dest'"));

        assert_eq!(
            detect_archive_format("/a/b/foo.TAR.GZ"),
            Some(ArchiveFormat::TarGz)
        );
        assert_eq!(
            detect_archive_format("/a/b/foo.tgz"),
            Some(ArchiveFormat::TarGz)
        );
        assert_eq!(
            detect_archive_format("/a/b/foo.ZIP"),
            Some(ArchiveFormat::Zip)
        );
        assert_eq!(detect_archive_format("/a/b/foo.txt"), None);
    }

    #[cfg(unix)]
    #[test]
    fn posix_escaped_argument_executes_literally_in_real_sh_without_injection() {
        use std::process::Command;

        let payload = "$(id) `uname` ; echo INJECTED 'single' \"double\" $HOME";
        let quoted = escape_posix_arg(payload).unwrap();
        let script = format!("printf '%s' {quoted}");
        let output = Command::new("sh").arg("-c").arg(&script).output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8_lossy(&output.stdout), payload);
    }

    #[tokio::test]
    async fn archive_ops_report_clear_error_when_ssh_exec_unavailable() {
        use crate::sftp::protocol::{
            PacketWriter, SSH_FXP_INIT, SSH_FXP_VERSION, read_packet, write_packet,
        };

        let (client_stream, mut server_stream) = tokio::io::duplex(16 * 1024);
        let srv = tokio::spawn(async move {
            let init = read_packet(&mut server_stream).await.unwrap();
            assert_eq!(init.packet_type, SSH_FXP_INIT);
            let mut ver = PacketWriter::new(SSH_FXP_VERSION);
            ver.write_u32(3);
            write_packet(&mut server_stream, &ver.finish())
                .await
                .unwrap();
            let _ = read_packet(&mut server_stream).await;
        });

        let client = SftpClient::from_stream(client_stream).await.unwrap();
        let compress_err = client
            .compress_remote(
                ArchiveFormat::TarGz,
                "/tmp",
                "test.tar.gz",
                &["a.txt".to_string()],
                None,
            )
            .await
            .unwrap_err();
        assert!(
            compress_err
                .to_string()
                .contains("SSH exec channel is unavailable")
        );

        let extract_err = client
            .extract_remote("/tmp/test.tar.gz", "/tmp/out", None, None)
            .await
            .unwrap_err();
        assert!(
            extract_err
                .to_string()
                .contains("SSH exec channel is unavailable")
        );

        client.close().await.unwrap();
        let _ = srv.await;
    }

    #[test]
    fn archive_exec_output_rejects_missing_exit_status_and_nonzero_codes() {
        use crate::session::ExecOutput;

        let ok = ExecOutput {
            stdout: b"done\n".to_vec(),
            stderr: Vec::new(),
            exit_status: Some(0),
        };
        assert_eq!(
            check_archive_exec_output("archive", &ok).unwrap(),
            ("done".to_string(), String::new())
        );

        let nonzero = ExecOutput {
            stdout: Vec::new(),
            stderr: b"tar: disk full\n".to_vec(),
            exit_status: Some(2),
        };
        let err_nz = check_archive_exec_output("archive", &nonzero).unwrap_err();
        assert!(err_nz.to_string().contains("tar: disk full"));

        // Missing exit_status (e.g. remote SIGKILL / OOM / interrupted channel) must NEVER be
        // treated as exit 0 success.
        let killed_no_stderr = ExecOutput {
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit_status: None,
        };
        let err_none = check_archive_exec_output("extract", &killed_no_stderr).unwrap_err();
        assert!(err_none.to_string().contains("without an exit status"));

        let killed_with_stderr = ExecOutput {
            stdout: Vec::new(),
            stderr: b"Killed".to_vec(),
            exit_status: None,
        };
        let err_none_stderr =
            check_archive_exec_output("archive", &killed_with_stderr).unwrap_err();
        assert!(
            err_none_stderr
                .to_string()
                .contains("without an exit status: Killed")
        );
    }
}
