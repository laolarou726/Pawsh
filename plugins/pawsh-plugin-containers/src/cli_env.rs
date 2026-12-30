//! Local container CLI `PATH` resolution and macOS login-shell environment hydration.
//!
//! When Pawsh is launched as a macOS `.app` bundle via `launchd` (Finder / Spotlight / Dock),
//! the process inherits only the minimal system `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`) and
//! lacks login-shell variables such as `DOCKER_HOST`, `DOCKER_CONTEXT`, `CONTAINER_HOST`, and
//! `KUBECONFIG`. This module resolves container CLIs across login-shell `PATH`, `/etc/paths`,
//! `/etc/paths.d/*`, and well-known macOS/Unix install locations, and injects the hydrated
//! environment into every spawned container subprocess without mutating process-global env vars.

#[cfg(any(unix, test))]
use std::ffi::{OsStr, OsString};
#[cfg(any(target_os = "macos", test))]
use std::io::Read as _;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt as _;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt as _;
#[cfg(any(unix, test))]
use std::path::{Path, PathBuf};
#[cfg(target_os = "macos")]
use std::time::Duration;
#[cfg(target_os = "macos")]
use tokio::io::AsyncReadExt as _;

#[cfg(any(target_os = "macos", test))]
const ENV_PROBE_BEGIN: &[u8] = b"__PAWSH_CTR_ENV_BEGIN__";
#[cfg(any(target_os = "macos", test))]
const ENV_PROBE_END: &[u8] = b"__PAWSH_CTR_ENV_END__";
#[cfg(target_os = "macos")]
const MAX_ENV_PROBE_BYTES: usize = 256 * 1024;
#[cfg(any(target_os = "macos", test))]
const MAX_PATH_FILE_BYTES: u64 = 64 * 1024;
#[cfg(all(target_os = "macos", not(test)))]
const INTERACTIVE_PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
#[cfg(all(target_os = "macos", not(test)))]
const LOGIN_PROBE_TIMEOUT: Duration = Duration::from_millis(1500);
#[cfg(target_os = "macos")]
const PROBE_REAP_TIMEOUT: Duration = Duration::from_secs(2);

/// Allowlisted container, Kubernetes, auth-plugin, proxy, and TLS variables captured from the
/// user's macOS login shell.
#[cfg(any(target_os = "macos", test))]
const CAPTURED_ENV_KEYS: &[&str] = &[
    // Docker
    "DOCKER_HOST",
    "DOCKER_CONTEXT",
    "DOCKER_CONFIG",
    "DOCKER_TLS_VERIFY",
    "DOCKER_CERT_PATH",
    "DOCKER_API_VERSION",
    "DOCKER_CLI_HINTS",
    "DOCKER_CLI_PLUGIN_EXTRA_DIRS",
    "COMPOSE_PROJECT_NAME",
    "BUILDKIT_HOST",
    // Podman / nerdctl / containerd / Lima / Colima
    "CONTAINER_HOST",
    "CONTAINER_SSHKEY",
    "CONTAINERS_CONF",
    "PODMAN_CONNECTION",
    "PODMAN_USERNS",
    "CONTAINERD_ADDRESS",
    "CONTAINERD_NAMESPACE",
    "NERDCTL_TOML",
    "COLIMA_HOME",
    "LIMA_HOME",
    "LIMA_INSTANCE",
    // Kubernetes & exec auth plugins
    "KUBECONFIG",
    "KUBECACHEDIR",
    "AWS_PROFILE",
    "AWS_DEFAULT_PROFILE",
    "AWS_REGION",
    "AWS_DEFAULT_REGION",
    "AWS_CONFIG_FILE",
    "AWS_SHARED_CREDENTIALS_FILE",
    "CLOUDSDK_CONFIG",
    "CLOUDSDK_ACTIVE_CONFIG_NAME",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "USE_GKE_GCLOUD_AUTH_PLUGIN",
    "AZURE_CONFIG_DIR",
    "OCI_CLI_PROFILE",
    "OCI_CLI_CONFIG_FILE",
    // XDG / SSH agent / Proxy / CA roots
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "SSH_AUTH_SOCK",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "http_proxy",
    "https_proxy",
    "no_proxy",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_EXTRA_CA_CERTS",
];

#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct LoginShellEnv {
    pub(crate) path: Option<OsString>,
    pub(crate) extra_vars: Vec<(String, String)>,
}

#[cfg(target_os = "macos")]
static MACOS_LOGIN_ENV: tokio::sync::OnceCell<LoginShellEnv> = tokio::sync::OnceCell::const_new();

#[cfg(any(target_os = "macos", test))]
fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Parses NUL-delimited `/usr/bin/env -0` output framed by sentinel markers.
///
/// Tolerates arbitrary shell banners or ANSI noise before `ENV_PROBE_BEGIN` and after
/// `ENV_PROBE_END`. Only `PATH` and keys listed in [`CAPTURED_ENV_KEYS`] are retained.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn parse_login_shell_env_output(raw: &[u8]) -> Option<LoginShellEnv> {
    let start_pos = find_subslice(raw, ENV_PROBE_BEGIN)?;
    let after_begin = &raw[start_pos + ENV_PROBE_BEGIN.len()..];
    let end_pos = find_subslice(after_begin, ENV_PROBE_END)?;
    let inner = &after_begin[..end_pos];

    let mut path: Option<OsString> = None;
    let mut extra_vars: Vec<(String, String)> = Vec::new();

    for entry in inner.split(|&b| b == 0) {
        let Some(eq_idx) = entry.iter().position(|&b| b == b'=') else {
            continue;
        };
        let key_bytes = &entry[..eq_idx];
        let val_bytes = &entry[eq_idx + 1..];
        if val_bytes.is_empty() {
            continue;
        }
        let Ok(key) = std::str::from_utf8(key_bytes) else {
            continue;
        };
        if key == "PATH" {
            #[cfg(unix)]
            {
                path = Some(OsStr::from_bytes(val_bytes).to_os_string());
            }
            #[cfg(not(unix))]
            {
                path = Some(OsString::from(
                    String::from_utf8_lossy(val_bytes).into_owned(),
                ));
            }
            continue;
        }
        if !CAPTURED_ENV_KEYS.contains(&key) {
            continue;
        }
        let Ok(val) = std::str::from_utf8(val_bytes) else {
            continue;
        };
        if let Some((_, existing)) = extra_vars.iter_mut().find(|(k, _)| k == key) {
            existing.clear();
            existing.push_str(val);
        } else {
            extra_vars.push((key.to_string(), val.to_string()));
        }
    }

    Some(LoginShellEnv { path, extra_vars })
}

/// Returns `true` when `path_var` is unset, empty, or contains only the minimal macOS
/// `launchd` GUI defaults (`/usr/bin`, `/bin`, `/usr/sbin`, `/sbin`).
#[cfg(any(unix, test))]
pub(crate) fn is_minimal_macos_gui_path(path_var: Option<&OsStr>) -> bool {
    let Some(raw) = path_var else {
        return true;
    };
    if raw.is_empty() {
        return true;
    }
    for dir in std::env::split_paths(raw) {
        let s = dir.to_string_lossy();
        if s.is_empty() {
            continue;
        }
        let trimmed = s.trim_end_matches('/');
        if !matches!(trimmed, "/usr/bin" | "/bin" | "/usr/sbin" | "/sbin") {
            return false;
        }
    }
    true
}

/// Returns `true` when Pawsh appears to have been launched outside an interactive shell
/// (minimal GUI `PATH` or unset/empty `SHLVL`) and should probe the macOS login shell once.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn should_probe_macos_login_shell(
    path_var: Option<&OsStr>,
    shlvl: Option<&OsStr>,
) -> bool {
    is_minimal_macos_gui_path(path_var) || shlvl.is_none_or(OsStr::is_empty)
}

#[cfg(target_os = "macos")]
async fn kill_and_reap_probe(child: &mut tokio::process::Child) {
    let _ = child.kill().await;
    let _ = tokio::time::timeout(PROBE_REAP_TIMEOUT, child.wait()).await;
}

/// Executes a single bounded, non-interactive login-shell environment probe.
#[cfg(target_os = "macos")]
pub(crate) async fn run_login_shell_env_probe(
    shell: &Path,
    args: &[&str],
    timeout: Duration,
) -> Option<LoginShellEnv> {
    let mut cmd = tokio::process::Command::new(shell);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .env("TERM", "dumb")
        .env("PAWSH_ENV_PROBE", "1")
        .env("DISABLE_AUTO_UPDATE", "true")
        .env("ZSH_DISABLE_COMPFIX", "true")
        .env("POWERLEVEL9K_INSTANT_PROMPT", "off");

    let mut child = cmd.spawn().ok()?;
    let stdout = child.stdout.take();

    let probe_fut = async {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout {
            let mut reader = pipe.take((MAX_ENV_PROBE_BYTES as u64).saturating_add(1));
            reader.read_to_end(&mut buf).await.ok()?;
        }
        if buf.len() > MAX_ENV_PROBE_BYTES {
            return None;
        }
        let _ = child.wait().await;
        parse_login_shell_env_output(&buf)
    };

    if let Ok(parsed) = tokio::time::timeout(timeout, probe_fut).await {
        if parsed.is_none() {
            kill_and_reap_probe(&mut child).await;
        }
        parsed
    } else {
        kill_and_reap_probe(&mut child).await;
        None
    }
}

#[cfg(all(target_os = "macos", not(test)))]
async fn probe_macos_login_shell_env() -> LoginShellEnv {
    let probe_script = "printf '%s' '__PAWSH_CTR_ENV_BEGIN__'; /usr/bin/env -0; printf '%s' '__PAWSH_CTR_ENV_END__'";

    let preferred_shell = std::env::var_os("SHELL")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute() && is_executable_file(p))
        .or_else(|| {
            let zsh = PathBuf::from("/bin/zsh");
            is_executable_file(&zsh).then_some(zsh)
        })
        .unwrap_or_else(|| PathBuf::from("/bin/sh"));

    let shell_name = preferred_shell
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .to_ascii_lowercase();

    let result = match shell_name.as_str() {
        "fish" => {
            run_login_shell_env_probe(
                &preferred_shell,
                &["-l", "-c", probe_script],
                INTERACTIVE_PROBE_TIMEOUT,
            )
            .await
        }
        "zsh" | "bash" => {
            let interactive = run_login_shell_env_probe(
                &preferred_shell,
                &["-i", "-l", "-c", probe_script],
                INTERACTIVE_PROBE_TIMEOUT,
            )
            .await;
            if interactive.is_some() {
                interactive
            } else {
                run_login_shell_env_probe(
                    &preferred_shell,
                    &["-l", "-c", probe_script],
                    LOGIN_PROBE_TIMEOUT,
                )
                .await
            }
        }
        _ => {
            let fallback_shell = {
                let zsh = PathBuf::from("/bin/zsh");
                if is_executable_file(&zsh) {
                    zsh
                } else {
                    PathBuf::from("/bin/sh")
                }
            };
            run_login_shell_env_probe(
                &fallback_shell,
                &["-l", "-c", probe_script],
                LOGIN_PROBE_TIMEOUT,
            )
            .await
        }
    };

    if let Some(env) = result {
        tracing::debug!(
            has_path = env.path.is_some(),
            captured_vars = env.extra_vars.len(),
            shell = %preferred_shell.display(),
            "hydrated macOS login-shell environment for container CLIs"
        );
        env
    } else {
        tracing::debug!(
            shell = %preferred_shell.display(),
            "macOS login-shell environment probe yielded no markers; falling back to static paths"
        );
        LoginShellEnv::default()
    }
}

/// Ensures macOS login-shell `PATH` and allowlisted container variables have been captured
/// once per process when running as a GUI bundle. No-op on non-macOS targets and in unit tests.
#[cfg_attr(
    any(not(target_os = "macos"), test),
    allow(
        clippy::unused_async,
        reason = "macOS non-test build awaits the one-shot login-shell env probe"
    )
)]
pub(crate) async fn ensure_local_env_hydrated() {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        let path_var = std::env::var_os("PATH");
        let shlvl = std::env::var_os("SHLVL");
        if should_probe_macos_login_shell(path_var.as_deref(), shlvl.as_deref()) {
            let _ = MACOS_LOGIN_ENV
                .get_or_init(probe_macos_login_shell_env)
                .await;
        }
    }
}

/// Reads newline-delimited directory entries from a `/etc/paths`-style file (bounded to 64 KiB).
#[cfg(any(target_os = "macos", test))]
pub(crate) fn read_path_list_file(path: &Path, home_dir: Option<&Path>) -> Vec<PathBuf> {
    let Ok(file) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut raw = String::new();
    if file
        .take(MAX_PATH_FILE_BYTES)
        .read_to_string(&mut raw)
        .is_err()
    {
        return Vec::new();
    }
    let mut dirs = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        dirs.push(pawsh_core::expand_tilde_with_home(trimmed, home_dir));
    }
    dirs
}

/// Reads `/etc/paths` followed by regular files inside `/etc/paths.d/` sorted lexicographically,
/// matching Apple's `path_helper(8)`.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn read_macos_etc_paths(
    etc_paths: &Path,
    etc_paths_d: &Path,
    home_dir: Option<&Path>,
) -> Vec<PathBuf> {
    let mut out = read_path_list_file(etc_paths, home_dir);
    let Ok(read_dir) = std::fs::read_dir(etc_paths_d) else {
        return out;
    };
    let mut entries: Vec<(OsString, PathBuf)> = read_dir
        .filter_map(Result::ok)
        .map(|entry| (entry.file_name(), entry.path()))
        .filter(|(_, path)| path.is_file())
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (_, file_path) in entries {
        out.extend(read_path_list_file(&file_path, home_dir));
    }
    out
}

/// Well-known macOS container runtime and package-manager CLI directories.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn macos_well_known_dirs(home_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/opt/homebrew/sbin"),
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/sbin"),
    ];
    if let Some(home) = home_dir {
        dirs.push(home.join(".orbstack/bin"));
        dirs.push(home.join(".docker/bin"));
        dirs.push(home.join(".rd/bin"));
    }
    dirs.extend([
        PathBuf::from("/Applications/Docker.app/Contents/Resources/bin"),
        PathBuf::from("/Applications/OrbStack.app/Contents/MacOS/xbin"),
        PathBuf::from("/opt/podman/bin"),
        PathBuf::from("/opt/local/bin"),
        PathBuf::from("/opt/local/sbin"),
    ]);
    if let Some(home) = home_dir {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join("bin"));
        dirs.push(home.join(".asdf/shims"));
        dirs.push(home.join(".local/share/mise/shims"));
        dirs.push(home.join(".nix-profile/bin"));
    }
    dirs.extend([
        PathBuf::from("/nix/var/nix/profiles/default/bin"),
        PathBuf::from("/run/current-system/sw/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/usr/sbin"),
        PathBuf::from("/sbin"),
    ]);
    dirs
}

/// Well-known Linux container runtime and user-local CLI directories.
#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn linux_well_known_dirs(home_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/local/bin"),
        PathBuf::from("/usr/local/sbin"),
    ];
    if let Some(home) = home_dir {
        dirs.push(home.join(".local/bin"));
        dirs.push(home.join("bin"));
        dirs.push(home.join(".rd/bin"));
        dirs.push(home.join(".nix-profile/bin"));
    }
    dirs.extend([
        PathBuf::from("/snap/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/run/current-system/sw/bin"),
        PathBuf::from("/usr/bin"),
        PathBuf::from("/bin"),
        PathBuf::from("/usr/sbin"),
        PathBuf::from("/sbin"),
    ]);
    dirs
}

#[cfg(any(unix, test))]
fn normalize_dir_key(dir: &Path) -> PathBuf {
    let raw = dir.as_os_str().to_string_lossy();
    let trimmed = raw.trim_end_matches('/');
    if trimmed.is_empty() {
        PathBuf::from("/")
    } else {
        PathBuf::from(trimmed)
    }
}

/// Merges process `PATH`, login-shell `PATH`, `/etc/paths*`, and platform fallback directories
/// into a deduplicated search list preserving first-occurrence precedence.
#[cfg(any(unix, test))]
pub(crate) fn merge_unix_search_dirs(
    process_path: Option<&OsStr>,
    login_shell_path: Option<&OsStr>,
    etc_paths: &[PathBuf],
    fallback_dirs: &[PathBuf],
    prefer_login_over_minimal_process_path: bool,
) -> Vec<PathBuf> {
    let process_dirs: Vec<PathBuf> = process_path.map_or_default(|raw| {
        std::env::split_paths(raw)
            .filter(|d| !d.as_os_str().is_empty())
            .collect()
    });
    let login_dirs: Vec<PathBuf> = login_shell_path.map_or_default(|raw| {
        std::env::split_paths(raw)
            .filter(|d| !d.as_os_str().is_empty())
            .collect()
    });

    let mut out = Vec::new();
    let mut push_unique = |dir: &Path| {
        if dir.as_os_str().is_empty() {
            return;
        }
        let key = normalize_dir_key(dir);
        if !out
            .iter()
            .any(|existing: &PathBuf| normalize_dir_key(existing) == key)
        {
            out.push(dir.to_path_buf());
        }
    };

    if prefer_login_over_minimal_process_path && is_minimal_macos_gui_path(process_path) {
        for dir in &login_dirs {
            push_unique(dir);
        }
        for dir in fallback_dirs {
            push_unique(dir);
        }
        for dir in etc_paths {
            push_unique(dir);
        }
        for dir in &process_dirs {
            push_unique(dir);
        }
    } else {
        for dir in &process_dirs {
            push_unique(dir);
        }
        for dir in &login_dirs {
            push_unique(dir);
        }
        for dir in etc_paths {
            push_unique(dir);
        }
        for dir in fallback_dirs {
            push_unique(dir);
        }
    }

    out
}

/// Returns `true` when `path` resolves (following symlinks) to a regular file with any Unix
/// execute bit set (`0o111`).
#[cfg(unix)]
pub(crate) fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

/// Resolves a Unix CLI binary directly (expanding leading `~/`) or across `search_dirs`,
/// skipping directories, broken symlinks, and non-executable files.
#[cfg(unix)]
pub(crate) fn resolve_unix_binary_in_dirs(
    binary: &str,
    search_dirs: &[PathBuf],
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains('/') {
        let expanded = pawsh_core::expand_tilde_with_home(trimmed, home_dir);
        return is_executable_file(&expanded).then_some(expanded);
    }
    for dir in search_dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(trimmed);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn current_unix_search_dirs() -> Vec<PathBuf> {
    let home = pawsh_core::env_home_dir();
    let process_path = std::env::var_os("PATH");
    #[cfg(target_os = "macos")]
    {
        let login_path = MACOS_LOGIN_ENV.get().and_then(|e| e.path.as_deref());
        let etc_paths = read_macos_etc_paths(
            Path::new("/etc/paths"),
            Path::new("/etc/paths.d"),
            home.as_deref(),
        );
        let fallback_dirs = macos_well_known_dirs(home.as_deref());
        merge_unix_search_dirs(
            process_path.as_deref(),
            login_path,
            &etc_paths,
            &fallback_dirs,
            true,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let fallback_dirs = linux_well_known_dirs(home.as_deref());
        merge_unix_search_dirs(process_path.as_deref(), None, &[], &fallback_dirs, false)
    }
}

/// Resolves a container CLI binary on Unix/macOS using hydrated login-shell `PATH`,
/// `/etc/paths*`, and well-known runtime install directories.
#[cfg(unix)]
pub(crate) fn detect_unix_binary(binary: &str) -> Option<PathBuf> {
    let home = pawsh_core::env_home_dir();
    let dirs = current_unix_search_dirs();
    resolve_unix_binary_in_dirs(binary, &dirs, home.as_deref())
}

#[cfg(unix)]
fn build_augmented_unix_path() -> Option<OsString> {
    let process_entries: Vec<PathBuf> = std::env::var_os("PATH").map_or_default(|raw| {
        std::env::split_paths(&raw)
            .filter(|d| !d.as_os_str().is_empty())
            .collect()
    });
    let filtered: Vec<PathBuf> = current_unix_search_dirs()
        .into_iter()
        .filter(|dir| {
            !dir.as_os_str().as_bytes().contains(&b':')
                && (dir.is_dir() || process_entries.iter().any(|p| p == dir))
        })
        .collect();
    if filtered.is_empty() {
        return None;
    }
    std::env::join_paths(filtered).ok()
}

/// Applies the augmented `PATH` and (on macOS) captured allowlisted login-shell variables to a
/// spawned [`tokio::process::Command`] without overwriting variables already set in the process.
pub(crate) fn apply_command_env(cmd: &mut tokio::process::Command) {
    #[cfg(unix)]
    {
        if let Some(path) = build_augmented_unix_path() {
            cmd.env("PATH", path);
        }
        #[cfg(target_os = "macos")]
        if let Some(login_env) = MACOS_LOGIN_ENV.get() {
            for (key, value) in &login_env.extra_vars {
                let already_set = std::env::var_os(key).is_some_and(|v| !v.is_empty());
                if !already_set {
                    cmd.env(key, value);
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

/// Applies the augmented `PATH` and (on macOS) captured allowlisted login-shell variables to a
/// spawned `portable-pty` [`portable_pty::CommandBuilder`].
pub(crate) fn apply_pty_env(cmd: &mut portable_pty::CommandBuilder) {
    #[cfg(unix)]
    {
        if let Some(path) = build_augmented_unix_path() {
            cmd.env("PATH", path);
        }
        #[cfg(target_os = "macos")]
        if let Some(login_env) = MACOS_LOGIN_ENV.get() {
            for (key, value) in &login_env.extra_vars {
                let already_set = cmd.get_env(key).is_some_and(|v| !v.is_empty());
                if !already_set {
                    cmd.env(key, value);
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = cmd;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new(label: &str) -> Self {
            let unique = format!(
                "pawsh-cli-env-test-{label}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            );
            let dir = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for ScopedTempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn detects_minimal_macos_gui_path_and_probe_condition() {
        assert!(is_minimal_macos_gui_path(None));
        assert!(is_minimal_macos_gui_path(Some(OsStr::new(""))));
        assert!(is_minimal_macos_gui_path(Some(OsStr::new(
            "/usr/bin:/bin:/usr/sbin:/sbin"
        ))));
        assert!(is_minimal_macos_gui_path(Some(OsStr::new(
            "/usr/bin/:/bin/:/sbin"
        ))));
        assert!(!is_minimal_macos_gui_path(Some(OsStr::new(
            "/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin"
        ))));
        assert!(!is_minimal_macos_gui_path(Some(OsStr::new(
            "/usr/local/bin:/usr/bin:/bin"
        ))));
        assert!(!is_minimal_macos_gui_path(Some(OsStr::new("/"))));

        assert!(should_probe_macos_login_shell(
            Some(OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")),
            Some(OsStr::new("1"))
        ));
        assert!(should_probe_macos_login_shell(
            Some(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin")),
            None
        ));
        assert!(should_probe_macos_login_shell(
            Some(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin")),
            Some(OsStr::new(""))
        ));
        assert!(!should_probe_macos_login_shell(
            Some(OsStr::new("/opt/homebrew/bin:/usr/bin:/bin")),
            Some(OsStr::new("1"))
        ));
    }

    #[test]
    fn merges_unix_search_dirs_with_gui_precedence_and_deduplication() {
        let home = Path::new("/Users/alice");
        let fallbacks = macos_well_known_dirs(Some(home));
        let etc_paths = vec![
            PathBuf::from("/usr/local/bin"),
            PathBuf::from("/opt/homebrew/bin"),
            PathBuf::from("/custom/etc/bin"),
        ];

        // Minimal macOS GUI PATH: login PATH -> fallbacks -> /etc/paths -> minimal process PATH.
        let gui_merged = merge_unix_search_dirs(
            Some(OsStr::new("/usr/bin:/bin:/usr/sbin:/sbin")),
            Some(OsStr::new("/custom/login/bin:/opt/homebrew/bin/")),
            &etc_paths,
            &fallbacks,
            true,
        );
        assert_eq!(gui_merged[0], PathBuf::from("/custom/login/bin"));
        assert_eq!(gui_merged[1], PathBuf::from("/opt/homebrew/bin/"));
        assert!(gui_merged.contains(&PathBuf::from("/Users/alice/.orbstack/bin")));
        assert!(gui_merged.contains(&PathBuf::from("/Users/alice/.rd/bin")));
        assert!(gui_merged.contains(&PathBuf::from("/custom/etc/bin")));
        let homebrew_count = gui_merged
            .iter()
            .filter(|p| normalize_dir_key(p) == Path::new("/opt/homebrew/bin"))
            .count();
        assert_eq!(homebrew_count, 1);

        // Non-minimal terminal PATH: process PATH order preserved first.
        let term_merged = merge_unix_search_dirs(
            Some(OsStr::new("/first/bin:/usr/bin:/bin")),
            Some(OsStr::new("/login/bin:/first/bin")),
            &etc_paths,
            &fallbacks,
            true,
        );
        assert_eq!(term_merged[0], PathBuf::from("/first/bin"));
        assert_eq!(term_merged[1], PathBuf::from("/usr/bin"));
        assert_eq!(term_merged[2], PathBuf::from("/bin"));
        assert_eq!(term_merged[3], PathBuf::from("/login/bin"));
        assert_eq!(
            term_merged
                .iter()
                .filter(|p| normalize_dir_key(p) == Path::new("/first/bin"))
                .count(),
            1
        );

        let linux_dirs = linux_well_known_dirs(Some(home));
        assert!(linux_dirs.contains(&PathBuf::from("/snap/bin")));
        assert!(linux_dirs.contains(&PathBuf::from("/usr/local/bin")));
    }

    #[test]
    fn reads_macos_etc_paths_and_sorted_paths_d_with_tilde_expansion() {
        let root = ScopedTempDir::new("etc-paths");
        let etc_paths = root.0.join("paths");
        let etc_paths_d = root.0.join("paths.d");
        std::fs::create_dir_all(&etc_paths_d).expect("create paths.d");
        std::fs::create_dir_all(etc_paths_d.join("00-subdir")).expect("create subdir");

        std::fs::write(
            &etc_paths,
            "# system defaults\n\n/usr/local/bin\n/usr/bin\n",
        )
        .expect("write paths");
        std::fs::write(etc_paths_d.join("20-tools"), "~/.dotnet/tools\n").expect("write 20-tools");
        std::fs::write(
            etc_paths_d.join("10-homebrew"),
            "/opt/homebrew/bin\n# comment\n",
        )
        .expect("write 10-homebrew");

        let parsed =
            read_macos_etc_paths(&etc_paths, &etc_paths_d, Some(Path::new("/Users/alice")));
        assert_eq!(
            parsed,
            vec![
                PathBuf::from("/usr/local/bin"),
                PathBuf::from("/usr/bin"),
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/Users/alice/.dotnet/tools"),
            ]
        );
    }

    #[test]
    fn parses_login_shell_env_output_with_noise_and_allowlist() {
        let raw = b"\x1b[32mWelcome!\x1b[0m\n__PAWSH_CTR_ENV_BEGIN__\
PATH=/opt/homebrew/bin:/Users/alice/.orbstack/bin:/usr/bin\0\
DOCKER_HOST=unix:///Users/alice/.orbstack/run/docker.sock\0\
KUBECONFIG=/tmp/a=b/config:/tmp/c\0\
TERM=xterm-256color\0\
PWD=/Users/alice\0\
SHLVL=1\0\
AWS_PROFILE=\0\
RANDOM_SECRET=should-not-capture\0\
__PAWSH_CTR_ENV_END__trailing noise";

        let parsed = parse_login_shell_env_output(raw).expect("markers should parse");
        assert_eq!(
            parsed.path,
            Some(OsString::from(
                "/opt/homebrew/bin:/Users/alice/.orbstack/bin:/usr/bin"
            ))
        );
        assert_eq!(
            parsed.extra_vars,
            vec![
                (
                    "DOCKER_HOST".to_string(),
                    "unix:///Users/alice/.orbstack/run/docker.sock".to_string()
                ),
                (
                    "KUBECONFIG".to_string(),
                    "/tmp/a=b/config:/tmp/c".to_string()
                ),
            ]
        );

        assert!(parse_login_shell_env_output(b"no markers here").is_none());
        assert!(parse_login_shell_env_output(b"__PAWSH_CTR_ENV_BEGIN__PATH=/bin").is_none());

        // Duplicate key keeps the last non-empty value.
        let dup = b"__PAWSH_CTR_ENV_BEGIN__DOCKER_CONTEXT=default\0DOCKER_CONTEXT=orbstack\0__PAWSH_CTR_ENV_END__";
        let dup_parsed = parse_login_shell_env_output(dup).expect("duplicate key parses");
        assert_eq!(
            dup_parsed.extra_vars,
            vec![("DOCKER_CONTEXT".to_string(), "orbstack".to_string())]
        );
    }

    #[cfg(unix)]
    #[test]
    fn resolve_unix_binary_checks_exec_bits_symlinks_and_tilde_expansion() {
        let root = ScopedTempDir::new("unix-resolve");
        let dir_a = root.0.join("dir_a");
        let dir_b = root.0.join("dir_b");
        let home = root.0.join("home");
        let home_bin = home.join("bin");
        for d in [&dir_a, &dir_b, &home_bin] {
            std::fs::create_dir_all(d).expect("create dir");
        }

        // Non-executable file in dir_a must be skipped.
        let non_exec = dir_a.join("docker");
        std::fs::write(&non_exec, b"#!/bin/sh\n").expect("write non-exec");
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644))
            .expect("chmod 644");

        // Directory colliding with binary name must be skipped.
        std::fs::create_dir_all(dir_a.join("podman")).expect("create podman dir");

        // Broken symlink must be skipped.
        std::os::unix::fs::symlink(root.0.join("does-not-exist"), dir_a.join("kubectl"))
            .expect("create broken symlink");

        // Real executable in dir_b + valid symlink in dir_b.
        let real_docker = dir_b.join("docker");
        std::fs::write(&real_docker, b"#!/bin/sh\n").expect("write real docker");
        std::fs::set_permissions(&real_docker, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        let podman_target = home_bin.join("podman-real");
        std::fs::write(&podman_target, b"#!/bin/sh\n").expect("write podman-real");
        std::fs::set_permissions(&podman_target, std::fs::Permissions::from_mode(0o755))
            .expect("chmod 755");
        let podman_link = dir_b.join("podman");
        std::os::unix::fs::symlink(&podman_target, &podman_link).expect("create valid symlink");

        let search_dirs = vec![dir_a, dir_b];
        assert_eq!(
            resolve_unix_binary_in_dirs("docker", &search_dirs, Some(&home)),
            Some(real_docker)
        );
        assert_eq!(
            resolve_unix_binary_in_dirs("podman", &search_dirs, Some(&home)),
            Some(podman_link)
        );
        assert_eq!(
            resolve_unix_binary_in_dirs("kubectl", &search_dirs, Some(&home)),
            None
        );
        assert_eq!(
            resolve_unix_binary_in_dirs("~/bin/podman-real", &[], Some(&home)),
            Some(podman_target)
        );
        assert_eq!(
            resolve_unix_binary_in_dirs("   ", &search_dirs, Some(&home)),
            None
        );
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_login_shell_probe_captures_env_and_enforces_timeout() {
        let script = "export DOCKER_HOST=unix:///tmp/test.sock; export KUBECONFIG=/tmp/kube; printf '%s' '__PAWSH_CTR_ENV_BEGIN__'; /usr/bin/env -0; printf '%s' '__PAWSH_CTR_ENV_END__'";
        let parsed = run_login_shell_env_probe(
            Path::new("/bin/sh"),
            &["-c", script],
            Duration::from_secs(2),
        )
        .await
        .expect("probe should succeed");

        assert!(parsed.path.is_some());
        assert!(
            parsed
                .extra_vars
                .iter()
                .any(|(k, v)| k == "DOCKER_HOST" && v == "unix:///tmp/test.sock")
        );
        assert!(
            parsed
                .extra_vars
                .iter()
                .any(|(k, v)| k == "KUBECONFIG" && v == "/tmp/kube")
        );

        let started = tokio::time::Instant::now();
        let timed_out = run_login_shell_env_probe(
            Path::new("/bin/sh"),
            &["-c", "sleep 10"],
            Duration::from_millis(120),
        )
        .await;
        assert!(timed_out.is_none());
        assert!(started.elapsed() < Duration::from_secs(2));
    }
}
