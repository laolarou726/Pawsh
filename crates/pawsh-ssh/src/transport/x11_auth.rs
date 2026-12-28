//! Pure-Rust binary `.Xauthority` parser and async `xauth` (`list` / `generate`) helpers
//! for SSH X11 forwarding cookie resolution.

use crate::transport::x11::{
    DEFAULT_FORWARD_X11_TIMEOUT_SECS, MAX_X11_AUTH_DATA_LEN, MAX_X11_AUTH_NAME_LEN,
    X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE, X11Error, decode_hex_zeroizing, parse_x11_display_details,
};
use russh::keys::key::safe_rng;
use russh::keys::ssh_key::rand_core::Rng;
use std::fmt::{self, Write as _};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::io::AsyncReadExt as _;
use zeroize::Zeroizing;

/// `libXau` `FamilyInternet` (4-byte IPv4 address).
pub const XAUTH_FAMILY_INTERNET: u16 = 0;
/// `libXau` `FamilyInternet6` (16-byte IPv6 address).
pub const XAUTH_FAMILY_INTERNET6: u16 = 6;
/// `libXau` `FamilyLocalHost`.
pub const XAUTH_FAMILY_LOCAL_HOST: u16 = 252;
/// `libXau` `FamilyLocal` (local hostname string).
pub const XAUTH_FAMILY_LOCAL: u16 = 256;
/// `libXau` `FamilyWild` (wildcard address matching any host).
pub const XAUTH_FAMILY_WILD: u16 = 65535;

/// Timeout applied to local `xauth list` / `xauth generate` subprocess invocations.
pub const XAUTH_COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

/// Maximum timeout passed to `xauth generate ... timeout <N>` so X.Org server millisecond
/// timers (`timeout * 1000` in 32-bit milliseconds) cannot overflow (~24.8 days).
pub const MAX_XAUTH_GENERATE_TIMEOUT_SECS: u64 = 2_147_483;

/// Maximum `.Xauthority` file size read into memory (1 MiB).
pub const MAX_XAUTHORITY_FILE_BYTES: usize = 1024 * 1024;

/// Maximum number of entries parsed from a single `.Xauthority` file.
pub const MAX_XAUTHORITY_ENTRIES: usize = 4096;

/// Maximum accepted length in bytes of an `.Xauthority` address field.
pub const MAX_XAUTHORITY_ADDR_LEN: usize = 1024;

/// Maximum accepted length in bytes of an `.Xauthority` display number field.
pub const MAX_XAUTHORITY_NUMBER_LEN: usize = 64;

/// Single parsed record from a binary `.Xauthority` file (`libXau` big-endian wire format).
///
/// The raw authorization cookie bytes are stored inside [`Zeroizing`] and redacted in [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct XAuthorityEntry {
    pub family: u16,
    pub address: Vec<u8>,
    pub number: Vec<u8>,
    pub name: Vec<u8>,
    pub data: Zeroizing<Vec<u8>>,
}

impl fmt::Debug for XAuthorityEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("XAuthorityEntry")
            .field("family", &self.family)
            .field("address_len", &self.address.len())
            .field("number", &String::from_utf8_lossy(&self.number))
            .field("name", &String::from_utf8_lossy(&self.name))
            .field("data_len", &self.data.len())
            .finish()
    }
}

/// Parses binary `.Xauthority` contents (`libXau` big-endian length-prefixed records)
/// with strict file-size, entry-count, and field-length limits.
pub fn parse_xauthority_bytes(raw: &[u8]) -> Result<Vec<XAuthorityEntry>, X11Error> {
    if raw.len() > MAX_XAUTHORITY_FILE_BYTES {
        return Err(X11Error::MalformedXauthority(format!(
            "file size {} exceeds maximum {} bytes",
            raw.len(),
            MAX_XAUTHORITY_FILE_BYTES
        )));
    }

    let mut entries = Vec::new();
    let mut offset = 0usize;

    while offset < raw.len() {
        if entries.len() >= MAX_XAUTHORITY_ENTRIES {
            return Err(X11Error::MalformedXauthority(format!(
                "entry count exceeds maximum {MAX_XAUTHORITY_ENTRIES}"
            )));
        }

        let family = read_be_u16(raw, &mut offset, "family")?;
        let address = read_len_prefixed(raw, &mut offset, MAX_XAUTHORITY_ADDR_LEN, "address")?;
        let number = read_len_prefixed(raw, &mut offset, MAX_XAUTHORITY_NUMBER_LEN, "number")?;
        let name = read_len_prefixed(raw, &mut offset, MAX_X11_AUTH_NAME_LEN, "auth name")?;
        let data = Zeroizing::new(read_len_prefixed(
            raw,
            &mut offset,
            MAX_X11_AUTH_DATA_LEN,
            "auth data",
        )?);

        entries.push(XAuthorityEntry {
            family,
            address,
            number,
            name,
            data,
        });
    }

    Ok(entries)
}

fn read_be_u16(raw: &[u8], offset: &mut usize, field: &str) -> Result<u16, X11Error> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| X11Error::MalformedXauthority(format!("offset overflow reading {field}")))?;
    let slice = raw.get(*offset..end).ok_or_else(|| {
        X11Error::MalformedXauthority(format!("truncated {field} at byte {}", *offset))
    })?;
    *offset = end;
    Ok(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_len_prefixed(
    raw: &[u8],
    offset: &mut usize,
    max_len: usize,
    field: &str,
) -> Result<Vec<u8>, X11Error> {
    let len = usize::from(read_be_u16(raw, offset, field)?);
    if len > max_len {
        return Err(X11Error::MalformedXauthority(format!(
            "{field} length {len} exceeds maximum {max_len}"
        )));
    }
    let end = offset
        .checked_add(len)
        .ok_or_else(|| X11Error::MalformedXauthority(format!("offset overflow reading {field}")))?;
    let slice = raw.get(*offset..end).ok_or_else(|| {
        X11Error::MalformedXauthority(format!(
            "truncated {field} payload (need {len} bytes at offset {})",
            *offset
        ))
    })?;
    *offset = end;
    Ok(slice.to_vec())
}

/// Reads and parses a binary `.Xauthority` file asynchronously with bounded size and timeout.
pub async fn read_xauthority_file_async(
    path: &Path,
    timeout: Duration,
) -> Result<Vec<XAuthorityEntry>, X11Error> {
    let deadline = tokio::time::Instant::now() + timeout;
    let file = tokio::time::timeout_at(deadline, tokio::fs::File::open(path))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!("timed out opening Xauthority file '{}'", path.display()),
            )
        })??;

    let max_read = u64::try_from(MAX_XAUTHORITY_FILE_BYTES.saturating_add(1)).unwrap_or(u64::MAX);
    let mut raw = Zeroizing::new(Vec::new());
    let mut limited = file.take(max_read);
    tokio::time::timeout_at(deadline, limited.read_to_end(&mut raw))
        .await
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::TimedOut,
                format!("timed out reading Xauthority file '{}'", path.display()),
            )
        })??;

    parse_xauthority_bytes(&raw)
}

/// Selects the best matching `MIT-MAGIC-COOKIE-1` raw cookie for `display` from parsed
/// `.Xauthority` entries, honoring exact display numbers, address families, and wildcards.
pub fn find_xauthority_cookie(
    entries: &[XAuthorityEntry],
    display: &str,
    local_hostname: Option<&str>,
) -> Option<Zeroizing<Vec<u8>>> {
    let details = parse_x11_display_details(display)?;
    let display_trimmed = display.trim();
    let launchd_socket_path = details.unix_socket_path.as_deref();

    let mut best: Option<(u8, &XAuthorityEntry)> = None;

    for entry in entries {
        if entry.name.as_slice() != X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.as_bytes()
            || entry.data.is_empty()
        {
            continue;
        }

        let number_score = if !details.display_number.is_empty()
            && entry.number.as_slice() == details.display_number.as_bytes()
        {
            2u8
        } else if entry.number.is_empty() {
            1u8
        } else {
            continue;
        };

        let Some(addr_score) = score_entry_address(
            entry,
            details.is_local,
            details.host.as_deref(),
            display_trimmed,
            launchd_socket_path,
            local_hostname,
        ) else {
            continue;
        };

        // Prioritize exact address matches first, then exact display number over wildcard.
        let total_score = addr_score.saturating_mul(4).saturating_add(number_score);
        let replace = match best {
            None => true,
            Some((best_score, _)) => total_score > best_score,
        };
        if replace {
            best = Some((total_score, entry));
        }
    }

    best.map(|(_, entry)| entry.data.clone())
}

fn score_entry_address(
    entry: &XAuthorityEntry,
    is_local: bool,
    display_host: Option<&str>,
    raw_display: &str,
    unix_socket_path: Option<&Path>,
    local_hostname: Option<&str>,
) -> Option<u8> {
    if entry.family == XAUTH_FAMILY_WILD {
        return Some(1);
    }

    if !is_local {
        let host = display_host?;
        if let Ok(v4) = host.parse::<Ipv4Addr>() {
            return (entry.family == XAUTH_FAMILY_INTERNET
                && entry.address.as_slice() == v4.octets())
            .then_some(10);
        }
        if let Ok(v6) = host.parse::<Ipv6Addr>() {
            return (entry.family == XAUTH_FAMILY_INTERNET6
                && entry.address.as_slice() == v6.octets())
            .then_some(10);
        }
        if entry.family == XAUTH_FAMILY_LOCAL
            && let Ok(addr_str) = std::str::from_utf8(&entry.address)
            && addr_str.eq_ignore_ascii_case(host)
        {
            return Some(9);
        }
        return None;
    }

    // Local display (`:0`, `unix:0`, launchd socket, `localhost:N`, `127.0.0.1:N`, `[::1]:N`).
    match entry.family {
        XAUTH_FAMILY_INTERNET => {
            if entry.address.as_slice() == Ipv4Addr::LOCALHOST.octets() {
                let explicit_v4 = display_host
                    .is_some_and(|h| h == "127.0.0.1" || h.eq_ignore_ascii_case("localhost"));
                Some(if explicit_v4 { 10 } else { 5 })
            } else {
                None
            }
        }
        XAUTH_FAMILY_INTERNET6 => {
            if entry.address.as_slice() == Ipv6Addr::LOCALHOST.octets() {
                let explicit_v6 =
                    display_host.is_some_and(|h| h == "::1" || h.eq_ignore_ascii_case("localhost"));
                Some(if explicit_v6 { 10 } else { 5 })
            } else {
                None
            }
        }
        XAUTH_FAMILY_LOCAL_HOST => Some(6),
        XAUTH_FAMILY_LOCAL => {
            let Ok(addr_str) = std::str::from_utf8(&entry.address) else {
                return None;
            };
            if let Some(local_name) = local_hostname {
                if addr_str.eq_ignore_ascii_case(local_name) {
                    return Some(9);
                }
                let addr_short = addr_str.split('.').next().unwrap_or(addr_str);
                let local_short = local_name.split('.').next().unwrap_or(local_name);
                if !addr_short.is_empty() && addr_short.eq_ignore_ascii_case(local_short) {
                    return Some(8);
                }
            }
            if addr_str.eq_ignore_ascii_case("localhost") {
                return Some(7);
            }
            if addr_str == raw_display
                || unix_socket_path
                    .and_then(|p| p.to_str())
                    .is_some_and(|p| addr_str == p)
            {
                return Some(9);
            }
            // If we could not determine the OS hostname at all, allow a local-family entry as a
            // last-resort local fallback (still below explicit loopback/localhost matches).
            if local_hostname.is_none() && !addr_str.is_empty() {
                return Some(3);
            }
            None
        }
        _ => None,
    }
}

/// Parses stdout returned by `xauth list <display>` and returns the first valid
/// `MIT-MAGIC-COOKIE-1` raw cookie bytes inside a zeroizing buffer.
pub fn parse_xauth_list_output(stdout: &str) -> Option<Zeroizing<Vec<u8>>> {
    for raw_line in stdout.lines() {
        let mut parts = raw_line.split_whitespace();
        let Some(_display_spec) = parts.next() else {
            continue;
        };
        let Some(proto) = parts.next() else {
            continue;
        };
        let Some(hex_cookie) = parts.next() else {
            continue;
        };
        if proto != X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE {
            continue;
        }
        if hex_cookie.is_empty() || hex_cookie.len() > MAX_X11_AUTH_DATA_LEN * 2 {
            continue;
        }
        if let Some(decoded) = decode_hex_zeroizing(hex_cookie)
            && !decoded.is_empty()
        {
            return Some(decoded);
        }
    }
    None
}

/// Returns `true` when `display` is safe to pass as a positional argument to `xauth`
/// (rejecting option-injection prefixes like `-` and whitespace/control characters).
fn is_safe_xauth_display_arg(display: &str) -> bool {
    let trimmed = display.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 512
        && !trimmed.starts_with('-')
        && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// Resolves the default `.Xauthority` path (`$XAUTHORITY` if set, otherwise `~/.Xauthority`).
pub fn default_xauthority_path() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("XAUTHORITY").filter(|p| !p.is_empty()) {
        return Some(PathBuf::from(path));
    }
    dirs::home_dir().map(|home| home.join(".Xauthority"))
}

/// Detects the current machine's local hostname for matching `FamilyLocal` `.Xauthority` records.
pub(crate) fn current_local_hostname() -> Option<String> {
    #[cfg(unix)]
    {
        let mut buf = [0u8; 256];
        // SAFETY: `buf` is a writable 256-byte array; passing `buf.len() - 1` guarantees the
        // trailing byte stays NUL even if POSIX `gethostname` truncates without NUL-terminating.
        let rc =
            unsafe { libc::gethostname(buf.as_mut_ptr().cast::<libc::c_char>(), buf.len() - 1) };
        if rc == 0 {
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let name = String::from_utf8_lossy(&buf[..end]).trim().to_string();
            if !name.is_empty() {
                return Some(name);
            }
        }
    }
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Locates the `xauth` executable asynchronously, including standard macOS XQuartz paths.
async fn resolve_xauth_program_async() -> PathBuf {
    if let Some(path_var) = std::env::var_os("PATH") {
        #[cfg(windows)]
        let candidates = ["xauth.exe", "xauth"];
        #[cfg(not(windows))]
        let candidates = ["xauth"];
        for dir in std::env::split_paths(&path_var) {
            for bin in candidates {
                let candidate = dir.join(bin);
                if tokio::fs::metadata(&candidate)
                    .await
                    .is_ok_and(|m| m.is_file())
                {
                    return candidate;
                }
            }
        }
    }
    #[cfg(unix)]
    {
        for fallback in [
            "/opt/X11/bin/xauth",
            "/usr/X11R6/bin/xauth",
            "/usr/bin/xauth",
        ] {
            let path = PathBuf::from(fallback);
            if tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_file()) {
                return path;
            }
        }
    }
    PathBuf::from("xauth")
}

/// RAII wrapper for a private (`0700` on Unix) temporary directory holding an ephemeral
/// `xauthority` file used by `xauth generate`.
struct TempXauthDir {
    dir: Option<PathBuf>,
    file: PathBuf,
}

impl TempXauthDir {
    async fn create() -> io::Result<Self> {
        tokio::task::spawn_blocking(Self::create_blocking)
            .await
            .map_err(|err| io::Error::other(format!("xauth temp dir task failed: {err}")))?
    }

    fn create_blocking() -> io::Result<Self> {
        let base = std::env::temp_dir();
        let pid = std::process::id();
        let mut rng = safe_rng();
        for _ in 0..16 {
            let mut nonce = [0u8; 12];
            rng.fill_bytes(&mut nonce);
            let mut suffix = String::with_capacity(24);
            for byte in nonce {
                let _ = write!(suffix, "{byte:02x}");
            }
            let dir = base.join(format!("pawsh-xauth-{pid}-{suffix}"));
            #[cfg(unix)]
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(not(unix))]
            let builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt as _;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => {
                    let file = dir.join("xauthority");
                    // Pre-create an empty owner-only (`0600`) authority file (matching OpenSSH)
                    // so `xauth -f` writes into a strictly private file from byte zero.
                    let mut opts = std::fs::OpenOptions::new();
                    opts.create_new(true).read(true).write(true);
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::OpenOptionsExt as _;
                        opts.mode(0o600);
                    }
                    if let Err(err) = opts.open(&file) {
                        let _ = std::fs::remove_dir_all(&dir);
                        return Err(err);
                    }
                    return Ok(Self {
                        dir: Some(dir),
                        file,
                    });
                }
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "failed to allocate unique temporary xauth directory",
        ))
    }

    async fn cleanup(mut self) {
        if let Some(dir) = self.dir.take()
            && let Err(err) = tokio::fs::remove_dir_all(&dir).await
            && err.kind() != io::ErrorKind::NotFound
        {
            tracing::debug!(path = %dir.display(), %err, "failed to remove temporary xauth directory");
        }
    }
}

impl Drop for TempXauthDir {
    fn drop(&mut self) {
        if let Some(ref dir) = self.dir
            && let Err(err) = std::fs::remove_dir_all(dir)
            && err.kind() != io::ErrorKind::NotFound
        {
            tracing::debug!(path = %dir.display(), %err, "failed to remove temporary xauth directory on drop");
        }
    }
}

async fn run_xauth_command(
    program: &Path,
    args: &[&str],
    timeout: Duration,
) -> Result<Zeroizing<String>, String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    let child = cmd
        .spawn()
        .map_err(|err| format!("failed to spawn '{}': {err}", program.display()))?;

    let output = tokio::time::timeout(timeout, child.wait_with_output())
        .await
        .map_err(|_| format!("xauth command timed out after {}ms", timeout.as_millis()))?
        .map_err(|err| format!("xauth command failed: {err}"))?;

    let stdout_bytes = Zeroizing::new(output.stdout);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "xauth exited with status {}: {}",
            output.status,
            stderr.trim()
        ));
    }

    Ok(Zeroizing::new(
        String::from_utf8_lossy(&stdout_bytes).into_owned(),
    ))
}

/// Runs `xauth list <display>` asynchronously with `timeout` and parses its `MIT-MAGIC-COOKIE-1`.
pub(crate) async fn run_xauth_list(
    xauth_program: &Path,
    display: &str,
    timeout: Duration,
) -> Result<Option<Zeroizing<Vec<u8>>>, String> {
    let trimmed = display.trim();
    if !is_safe_xauth_display_arg(trimmed) {
        return Err("invalid X11 display argument for xauth list".to_string());
    }
    let stdout = run_xauth_command(xauth_program, &["list", trimmed], timeout).await?;
    Ok(parse_xauth_list_output(&stdout))
}

/// Generates a short-lived untrusted X11 cookie via
/// `xauth -f <temp> generate <display> MIT-MAGIC-COOKIE-1 untrusted timeout <N>`
/// and reads back the generated cookie from the isolated temporary authority file.
pub(crate) async fn run_xauth_generate_untrusted(
    xauth_program: &Path,
    display: &str,
    timeout_secs: u64,
    cmd_timeout: Duration,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let trimmed = display.trim();
    if !is_safe_xauth_display_arg(trimmed) {
        return Err("invalid X11 display argument for xauth generate".to_string());
    }

    let clamped_timeout = if timeout_secs == 0 {
        MAX_XAUTH_GENERATE_TIMEOUT_SECS
    } else {
        timeout_secs.min(MAX_XAUTH_GENERATE_TIMEOUT_SECS)
    };
    let timeout_arg = clamped_timeout.to_string();

    let temp_dir = TempXauthDir::create()
        .await
        .map_err(|err| format!("failed to create temporary xauth directory: {err}"))?;
    let Some(temp_file_str) = temp_dir.file.to_str() else {
        temp_dir.cleanup().await;
        return Err("temporary xauth path is not valid UTF-8".to_string());
    };

    let gen_args = [
        "-f",
        temp_file_str,
        "generate",
        trimmed,
        X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE,
        "untrusted",
        "timeout",
        &timeout_arg,
    ];
    let gen_result = run_xauth_command(xauth_program, &gen_args, cmd_timeout).await;
    if let Err(err) = gen_result {
        temp_dir.cleanup().await;
        return Err(err);
    }

    // Read the freshly generated untrusted cookie directly from the isolated temporary file.
    let local_hostname = current_local_hostname();
    let from_file = match read_xauthority_file_async(&temp_dir.file, cmd_timeout).await {
        Ok(entries) => find_xauthority_cookie(&entries, trimmed, local_hostname.as_deref())
            .or_else(|| {
                entries
                    .iter()
                    .find(|e| {
                        e.name.as_slice() == X11_AUTH_PROTOCOL_MIT_MAGIC_COOKIE.as_bytes()
                            && !e.data.is_empty()
                    })
                    .map(|e| e.data.clone())
            }),
        Err(err) => {
            tracing::debug!(%err, "failed to parse temporary xauth generate file directly");
            None
        }
    };

    if let Some(cookie) = from_file {
        temp_dir.cleanup().await;
        return Ok(cookie);
    }

    // Fallback: ask `xauth -f <temp> list <display>` to decode the temporary file.
    let list_args = ["-f", temp_file_str, "list", trimmed];
    let list_res = run_xauth_command(xauth_program, &list_args, cmd_timeout).await;
    temp_dir.cleanup().await;

    let stdout = list_res?;
    parse_xauth_list_output(&stdout).ok_or_else(|| {
        "xauth generate succeeded but produced no MIT-MAGIC-COOKIE-1 entry".to_string()
    })
}

/// Resolves the real local `MIT-MAGIC-COOKIE-1` cookie for `display` asynchronously by first
/// parsing `xauthority_path` directly in pure Rust and falling back to `xauth list <display>`.
pub(crate) async fn resolve_real_x11_cookie_with_sources(
    x11_display: &str,
    xauthority_path: Option<&Path>,
    local_hostname: Option<&str>,
    xauth_program: Option<&Path>,
    cmd_timeout: Duration,
) -> Option<Zeroizing<Vec<u8>>> {
    if let Some(path) = xauthority_path {
        match read_xauthority_file_async(path, cmd_timeout).await {
            Ok(entries) => {
                if let Some(cookie) = find_xauthority_cookie(&entries, x11_display, local_hostname)
                {
                    return Some(cookie);
                }
            }
            Err(X11Error::Io(ref err)) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => {
                tracing::warn!(
                    path = %path.display(),
                    %err,
                    "failed to parse local .Xauthority file; falling back to xauth list"
                );
            }
        }
    }

    if let Some(program) = xauth_program {
        match run_xauth_list(program, x11_display, cmd_timeout).await {
            Ok(Some(cookie)) => return Some(cookie),
            Ok(None) => {}
            Err(err) => {
                tracing::debug!(display = %x11_display, %err, "xauth list fallback unavailable or failed");
            }
        }
    }

    None
}

/// Resolves the local X11 cookie honoring `ForwardX11Trusted` and `ForwardX11Timeout`.
///
/// - When `trusted == false`, first tries `xauth generate <display> MIT-MAGIC-COOKIE-1 untrusted
///   timeout <N>`; if `xauth` is unavailable or fails, logs a `tracing::warn!` and falls back to
///   the real local cookie from `$XAUTHORITY` / `~/.Xauthority` or `xauth list`.
/// - When `trusted == true`, resolves the real local cookie directly.
pub(crate) async fn resolve_x11_cookie_for_mode_with_sources(
    x11_display: &str,
    trusted: bool,
    timeout_secs: Option<u64>,
    xauthority_path: Option<&Path>,
    local_hostname: Option<&str>,
    xauth_program: Option<&Path>,
    cmd_timeout: Duration,
) -> Option<Zeroizing<Vec<u8>>> {
    if !trusted {
        let effective_timeout = match timeout_secs {
            None => DEFAULT_FORWARD_X11_TIMEOUT_SECS,
            Some(0) => MAX_XAUTH_GENERATE_TIMEOUT_SECS,
            Some(secs) => secs.min(MAX_XAUTH_GENERATE_TIMEOUT_SECS),
        };
        if let Some(program) = xauth_program {
            match run_xauth_generate_untrusted(program, x11_display, effective_timeout, cmd_timeout)
                .await
            {
                Ok(cookie) => return Some(cookie),
                Err(reason) => {
                    tracing::warn!(
                        display = %x11_display,
                        %reason,
                        "untrusted X11 xauth generate failed; falling back to real local X11 cookie"
                    );
                }
            }
        } else {
            tracing::warn!(
                display = %x11_display,
                "xauth binary unavailable for untrusted X11 forwarding; falling back to real local X11 cookie"
            );
        }
    }

    resolve_real_x11_cookie_with_sources(
        x11_display,
        xauthority_path,
        local_hostname,
        xauth_program,
        cmd_timeout,
    )
    .await
}

/// Resolves the local X11 cookie using system defaults (`$XAUTHORITY` / `~/.Xauthority` and `xauth`).
pub(crate) async fn resolve_x11_cookie_for_mode(
    display: &str,
    trusted: bool,
    timeout_secs: Option<u64>,
) -> Option<Zeroizing<Vec<u8>>> {
    let xauthority_path = default_xauthority_path();
    let local_hostname = current_local_hostname();
    let xauth_program = resolve_xauth_program_async().await;
    resolve_x11_cookie_for_mode_with_sources(
        display,
        trusted,
        timeout_secs,
        xauthority_path.as_deref(),
        local_hostname.as_deref(),
        Some(xauth_program.as_path()),
        XAUTH_COMMAND_TIMEOUT,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_xauthority_record(
        out: &mut Vec<u8>,
        family: u16,
        address: &[u8],
        number: &[u8],
        name: &[u8],
        data: &[u8],
    ) {
        out.extend_from_slice(&family.to_be_bytes());
        out.extend_from_slice(&u16::try_from(address.len()).unwrap().to_be_bytes());
        out.extend_from_slice(address);
        out.extend_from_slice(&u16::try_from(number.len()).unwrap().to_be_bytes());
        out.extend_from_slice(number);
        out.extend_from_slice(&u16::try_from(name.len()).unwrap().to_be_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
        out.extend_from_slice(data);
    }

    #[test]
    fn parses_multi_record_binary_xauthority_and_matches_display_precedence() {
        let cookie_local_0 = [0x11u8; 16];
        let cookie_wild_0 = [0x22u8; 16];
        let cookie_ipv4_10 = [0x33u8; 16];
        let cookie_ipv6_1 = [0x44u8; 16];
        let cookie_remote = [0x55u8; 16];
        let cookie_xdm = [0x99u8; 16];

        let mut raw = Vec::new();
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_WILD,
            b"",
            b"",
            b"MIT-MAGIC-COOKIE-1",
            &cookie_wild_0,
        );
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_LOCAL,
            b"workstation",
            b"0",
            b"XDM-AUTHORIZATION-1",
            &cookie_xdm,
        );
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_LOCAL,
            b"workstation",
            b"0",
            b"MIT-MAGIC-COOKIE-1",
            &cookie_local_0,
        );
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_INTERNET,
            &[127, 0, 0, 1],
            b"10",
            b"MIT-MAGIC-COOKIE-1",
            &cookie_ipv4_10,
        );
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_INTERNET6,
            &Ipv6Addr::LOCALHOST.octets(),
            b"1",
            b"MIT-MAGIC-COOKIE-1",
            &cookie_ipv6_1,
        );
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_INTERNET,
            &[192, 168, 1, 9],
            b"2",
            b"MIT-MAGIC-COOKIE-1",
            &cookie_remote,
        );

        let entries = parse_xauthority_bytes(&raw).expect("valid .Xauthority");
        assert_eq!(entries.len(), 6);

        // Debug representation must never leak raw cookie bytes.
        let dbg = format!("{:?}", entries[2]);
        assert!(!dbg.contains("17, 17") && !dbg.contains("1111"));

        // Local display `:0` prefers exact FamilyLocal hostname match over FamilyWild.
        assert_eq!(
            find_xauthority_cookie(&entries, ":0", Some("workstation"))
                .as_deref()
                .map(Vec::as_slice),
            Some(cookie_local_0.as_slice())
        );
        // FQDN local hostname matches short hostname entry in .Xauthority.
        assert_eq!(
            find_xauthority_cookie(&entries, "unix:0.1", Some("workstation.corp.local"))
                .as_deref()
                .map(Vec::as_slice),
            Some(cookie_local_0.as_slice())
        );
        // macOS XQuartz launchd display `:0` resolves display number 0.
        assert_eq!(
            find_xauthority_cookie(
                &entries,
                "/private/tmp/com.apple.launchd.abc/org.xquartz:0",
                Some("workstation")
            )
            .as_deref()
            .map(Vec::as_slice),
            Some(cookie_local_0.as_slice())
        );
        // Loopback IPv4 display `localhost:10.0` matches FamilyInternet 127.0.0.1 display 10.
        assert_eq!(
            find_xauthority_cookie(&entries, "localhost:10.0", Some("workstation"))
                .as_deref()
                .map(Vec::as_slice),
            Some(cookie_ipv4_10.as_slice())
        );
        // IPv6 loopback `[::1]:1.0` matches FamilyInternet6 ::1 display 1.
        assert_eq!(
            find_xauthority_cookie(&entries, "[::1]:1.0", Some("workstation"))
                .as_deref()
                .map(Vec::as_slice),
            Some(cookie_ipv6_1.as_slice())
        );
        // Explicit remote display `192.168.1.9:2` matches exact IPv4 entry.
        assert_eq!(
            find_xauthority_cookie(&entries, "192.168.1.9:2", Some("workstation"))
                .as_deref()
                .map(Vec::as_slice),
            Some(cookie_remote.as_slice())
        );
        // Unmatched display falls back to wildcard entry.
        assert_eq!(
            find_xauthority_cookie(&entries, "10.0.0.5:9", Some("workstation"))
                .as_deref()
                .map(Vec::as_slice),
            Some(cookie_wild_0.as_slice())
        );
    }

    #[test]
    fn rejects_truncated_and_oversized_xauthority_inputs() {
        // Truncated family header (1 byte).
        assert!(matches!(
            parse_xauthority_bytes(&[0x01]),
            Err(X11Error::MalformedXauthority(_))
        ));

        // Truncated address payload (claims 10 bytes, only 2 present).
        let truncated_addr = [0x01, 0x00, 0x00, 0x0a, b'a', b'b'];
        assert!(matches!(
            parse_xauthority_bytes(&truncated_addr),
            Err(X11Error::MalformedXauthority(_))
        ));

        // Oversized auth data field (> MAX_X11_AUTH_DATA_LEN).
        let mut oversized_field = Vec::new();
        oversized_field.extend_from_slice(&XAUTH_FAMILY_LOCAL.to_be_bytes());
        oversized_field.extend_from_slice(&0u16.to_be_bytes()); // addr
        oversized_field.extend_from_slice(&0u16.to_be_bytes()); // num
        oversized_field.extend_from_slice(&0u16.to_be_bytes()); // name
        oversized_field.extend_from_slice(
            &u16::try_from(MAX_X11_AUTH_DATA_LEN + 1)
                .unwrap()
                .to_be_bytes(),
        );
        assert!(matches!(
            parse_xauthority_bytes(&oversized_field),
            Err(X11Error::MalformedXauthority(_))
        ));

        // Oversized file (> MAX_XAUTHORITY_FILE_BYTES).
        let oversized_file = vec![0u8; MAX_XAUTHORITY_FILE_BYTES + 1];
        assert!(matches!(
            parse_xauthority_bytes(&oversized_file),
            Err(X11Error::MalformedXauthority(_))
        ));
    }

    #[test]
    fn parses_xauth_list_stdout_and_ignores_other_protocols() {
        let stdout = "\
myhost/unix:0  XDM-AUTHORIZATION-1  deadbeefdeadbeef\n\
myhost/unix:0  MIT-MAGIC-COOKIE-1  0123456789abcdef0011223344556677\n\
";
        let cookie = parse_xauth_list_output(stdout).expect("parse MIT-MAGIC-COOKIE-1");
        assert_eq!(
            cookie.as_slice(),
            &[
                0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55,
                0x66, 0x77
            ]
        );

        assert!(parse_xauth_list_output("myhost/unix:0  MIT-MAGIC-COOKIE-1  zzzz").is_none());
        assert!(parse_xauth_list_output("myhost/unix:0  MIT-MAGIC-COOKIE-1  abc").is_none());
        assert!(parse_xauth_list_output("").is_none());
    }

    #[tokio::test]
    async fn reads_xauthority_file_async_and_falls_back_when_untrusted_xauth_missing() {
        let dir = TempXauthDir::create().await.expect("create temp dir");
        let real_cookie = [
            0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60,
            0x70, 0x80,
        ];
        let mut raw = Vec::new();
        encode_xauthority_record(
            &mut raw,
            XAUTH_FAMILY_LOCAL,
            b"test-box",
            b"0",
            b"MIT-MAGIC-COOKIE-1",
            &real_cookie,
        );
        tokio::fs::write(&dir.file, &raw)
            .await
            .expect("write .Xauthority");

        // Trusted mode reads real cookie directly from .Xauthority.
        let trusted = resolve_x11_cookie_for_mode_with_sources(
            ":0",
            true,
            None,
            Some(&dir.file),
            Some("test-box"),
            None,
            Duration::from_secs(2),
        )
        .await
        .expect("trusted real cookie");
        assert_eq!(trusted.as_slice(), &real_cookie);

        // Untrusted mode when xauth binary is unavailable/fails logs warning and falls back to real cookie.
        let missing_xauth = dir.file.with_file_name("nonexistent-xauth-bin");
        let fallback = resolve_x11_cookie_for_mode_with_sources(
            ":0",
            false,
            Some(600),
            Some(&dir.file),
            Some("test-box"),
            Some(&missing_xauth),
            Duration::from_secs(2),
        )
        .await
        .expect("untrusted fallback real cookie");
        assert_eq!(fallback.as_slice(), &real_cookie);

        dir.cleanup().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn untrusted_mode_invokes_xauth_generate_and_reads_generated_cookie() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TempXauthDir::create().await.expect("create temp dir");
        let fake_xauth = dir.file.with_file_name("mock-xauth.sh");
        let real_xauth_file = dir.file.with_file_name("real-xauthority");

        // Real cookie in user's .Xauthority differs from the generated untrusted cookie.
        let real_cookie = [0x11u8; 16];
        let mut real_raw = Vec::new();
        encode_xauthority_record(
            &mut real_raw,
            XAUTH_FAMILY_LOCAL,
            b"test-box",
            b"0",
            b"MIT-MAGIC-COOKIE-1",
            &real_cookie,
        );
        tokio::fs::write(&real_xauth_file, &real_raw)
            .await
            .expect("write real xauthority");

        // Prepare binary .Xauthority bytes for the generated untrusted cookie (`0xaa..0xaa` 16 bytes)
        // that the mock `xauth` script writes to `-f <file>` only when invoked with exact expected args.
        let untrusted_cookie = [
            0xaa, 0xbb, 0xcc, 0xdd, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a,
            0x0b, 0x0c,
        ];
        let mut gen_raw = Vec::new();
        encode_xauthority_record(
            &mut gen_raw,
            XAUTH_FAMILY_WILD,
            b"",
            b"0",
            b"MIT-MAGIC-COOKIE-1",
            &untrusted_cookie,
        );
        let gen_template = dir.file.with_file_name("generated-template.bin");
        tokio::fs::write(&gen_template, &gen_raw)
            .await
            .expect("write template");

        let script = format!(
            "#!/bin/sh\n\
            if [ \"$1\" = \"-f\" ] && [ \"$3\" = \"generate\" ] && [ \"$4\" = \":0\" ] && [ \"$5\" = \"MIT-MAGIC-COOKIE-1\" ] && [ \"$6\" = \"untrusted\" ] && [ \"$7\" = \"timeout\" ] && [ \"$8\" = \"900\" ]; then\n\
              cp '{}' \"$2\"\n\
              exit 0\n\
            fi\n\
            exit 1\n",
            gen_template.display()
        );
        tokio::fs::write(&fake_xauth, script)
            .await
            .expect("write mock xauth");
        std::fs::set_permissions(&fake_xauth, std::fs::Permissions::from_mode(0o700))
            .expect("chmod mock xauth");

        let resolved = resolve_x11_cookie_for_mode_with_sources(
            ":0",
            false,
            Some(900),
            Some(&real_xauth_file),
            Some("test-box"),
            Some(&fake_xauth),
            Duration::from_secs(5),
        )
        .await
        .expect("untrusted generated cookie");

        assert_eq!(resolved.as_slice(), &untrusted_cookie);
        assert_ne!(resolved.as_slice(), &real_cookie);

        dir.cleanup().await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn xauth_list_fallback_and_subprocess_timeout_work_cleanly() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = TempXauthDir::create().await.expect("create temp dir");
        let missing_xauth_file = dir.file.with_file_name("does-not-exist-xauthority");

        // 1. When .Xauthority is absent, `xauth list <display>` fallback supplies the cookie.
        let list_script = dir.file.with_file_name("mock-xauth-list.sh");
        tokio::fs::write(
            &list_script,
            "#!/bin/sh\n\
            if [ \"$1\" = \"list\" ] && [ \"$2\" = \":7\" ]; then\n\
              printf 'testhost/unix:7  MIT-MAGIC-COOKIE-1  00112233445566778899aabbccddeeff\\n'\n\
              exit 0\n\
            fi\n\
            exit 1\n",
        )
        .await
        .expect("write list mock");
        std::fs::set_permissions(&list_script, std::fs::Permissions::from_mode(0o700))
            .expect("chmod list mock");

        let from_list = resolve_real_x11_cookie_with_sources(
            ":7",
            Some(&missing_xauth_file),
            Some("testhost"),
            Some(&list_script),
            Duration::from_secs(2),
        )
        .await
        .expect("cookie from xauth list fallback");
        assert_eq!(
            from_list.as_slice(),
            &[
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff
            ]
        );

        // 2. A hanging `xauth` subprocess is terminated promptly once `cmd_timeout` elapses.
        let hang_script = dir.file.with_file_name("mock-xauth-hang.sh");
        tokio::fs::write(&hang_script, "#!/bin/sh\nsleep 10\n")
            .await
            .expect("write hang mock");
        std::fs::set_permissions(&hang_script, std::fs::Permissions::from_mode(0o700))
            .expect("chmod hang mock");

        let start = std::time::Instant::now();
        let err = run_xauth_list(&hang_script, ":7", Duration::from_millis(120))
            .await
            .expect_err("hanging xauth must time out");
        assert!(err.contains("timed out"), "unexpected error: {err}");
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "timeout took too long: {:?}",
            start.elapsed()
        );

        dir.cleanup().await;
    }
}
