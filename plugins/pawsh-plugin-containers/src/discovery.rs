//! Async, non-blocking auto-discovery and JSON/CLI output parsers for Docker, Podman, and
//! Kubernetes (`kubectl`).
//!
//! All subprocess probes run with bounded timeouts and gracefully report unavailability when a
//! CLI binary is absent or its daemon/cluster is offline.

use crate::argv::{remote_binary_name, shell_quote_posix, validate_identifier};
use crate::model::{
    ContainerInfo, ContainerRuntime, ContainerState, ContainersPluginConfig, KubeContainerStatus,
    KubeContext, KubePodInfo, KubePodPhase, RemoteKubeSelection,
};
use pawsh_core::{SessionId, TransportError};
use pawsh_plugin_api::RemoteCommandRunner;
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
#[cfg(any(target_os = "windows", test))]
use std::ffi::OsString;
#[cfg(any(target_os = "windows", test))]
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Per-CLI probe timeout so offline daemons or unreachable clusters never stall discovery.
const CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Per-probe timeout for remote SSH exec discovery commands.
const REMOTE_CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(6);

const SENTINEL_PREFIX: &str = "===PAWSH_CTR_";
const MARKER_DOCKER_MISSING: &str = "===PAWSH_CTR_DOCKER_MISSING===";
const MARKER_DOCKER_OK: &str = "===PAWSH_CTR_DOCKER_OK===";
const MARKER_DOCKER_ERR: &str = "===PAWSH_CTR_DOCKER_ERR===";
const MARKER_PODMAN_MISSING: &str = "===PAWSH_CTR_PODMAN_MISSING===";
const MARKER_PODMAN_OK: &str = "===PAWSH_CTR_PODMAN_OK===";
const MARKER_PODMAN_ERR: &str = "===PAWSH_CTR_PODMAN_ERR===";
const MARKER_NERDCTL_MISSING: &str = "===PAWSH_CTR_NERDCTL_MISSING===";
const MARKER_NERDCTL_OK: &str = "===PAWSH_CTR_NERDCTL_OK===";
const MARKER_NERDCTL_ERR: &str = "===PAWSH_CTR_NERDCTL_ERR===";
const MARKER_K8S_MISSING: &str = "===PAWSH_CTR_K8S_MISSING===";
const MARKER_K8S_CFG_JSON: &str = "===PAWSH_CTR_K8S_CFG_JSON===";
const MARKER_K8S_CFG_TEXT: &str = "===PAWSH_CTR_K8S_CFG_TEXT===";
const MARKER_K8S_CFG_ERR: &str = "===PAWSH_CTR_K8S_CFG_ERR===";
const MARKER_K8S_PODS_OK: &str = "===PAWSH_CTR_K8S_PODS_OK===";
const MARKER_K8S_PODS_ERR: &str = "===PAWSH_CTR_K8S_PODS_ERR===";

/// Cached discovery snapshot across Docker, Podman, and Kubernetes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoverySnapshot {
    pub docker_available: bool,
    pub docker_error: Option<String>,
    pub docker_containers: Vec<ContainerInfo>,

    pub podman_available: bool,
    pub podman_error: Option<String>,
    pub podman_containers: Vec<ContainerInfo>,

    pub nerdctl_available: bool,
    pub nerdctl_error: Option<String>,
    pub nerdctl_containers: Vec<ContainerInfo>,

    pub kubectl_available: bool,
    pub kubectl_error: Option<String>,
    pub kube_contexts: Vec<KubeContext>,
    pub current_context: Option<String>,
    pub kube_namespaces: Vec<String>,
    pub kube_pods: Vec<KubePodInfo>,

    pub last_refreshed_epoch_secs: Option<u64>,
    pub refreshing: bool,
    /// Top-level remote discovery error (e.g. disconnected SSH session or non-POSIX shell).
    pub remote_error: Option<String>,
}

impl DiscoverySnapshot {
    /// Returns all discovered Docker + Podman + nerdctl containers combined.
    pub fn all_containers(&self) -> impl Iterator<Item = &ContainerInfo> {
        self.docker_containers
            .iter()
            .chain(self.podman_containers.iter())
            .chain(self.nerdctl_containers.iter())
    }

    /// Total number of discovered containers + pods.
    pub fn total_items(&self) -> usize {
        self.docker_containers.len()
            + self.podman_containers.len()
            + self.nerdctl_containers.len()
            + self.kube_pods.len()
    }

    /// Returns `true` when every UI-visible field of `self` matches `other`, ignoring
    /// `last_refreshed_epoch_secs` and `refreshing`.
    pub fn content_eq(&self, other: &Self) -> bool {
        self.docker_available == other.docker_available
            && self.docker_error == other.docker_error
            && self.docker_containers == other.docker_containers
            && self.podman_available == other.podman_available
            && self.podman_error == other.podman_error
            && self.podman_containers == other.podman_containers
            && self.nerdctl_available == other.nerdctl_available
            && self.nerdctl_error == other.nerdctl_error
            && self.nerdctl_containers == other.nerdctl_containers
            && self.kubectl_available == other.kubectl_available
            && self.kubectl_error == other.kubectl_error
            && self.kube_contexts == other.kube_contexts
            && self.current_context == other.current_context
            && self.kube_namespaces == other.kube_namespaces
            && self.kube_pods == other.kube_pods
            && self.remote_error == other.remote_error
    }

    /// Applies a completed discovery refresh, returning `true` only when the UI should repaint.
    ///
    /// Preserves already-discovered containers/pods across transient remote probe failures so
    /// the sidebar shows a warning banner instead of flashing to the empty state.
    pub fn apply_refresh(&mut self, mut incoming: Self) -> bool {
        incoming.refreshing = false;

        let had_runtimes = self.docker_available
            || self.podman_available
            || self.nerdctl_available
            || self.kubectl_available;
        let incoming_empty_with_remote_err = incoming.remote_error.is_some()
            && self.last_refreshed_epoch_secs.is_some()
            && had_runtimes
            && !incoming.docker_available
            && !incoming.podman_available
            && !incoming.nerdctl_available
            && !incoming.kubectl_available;

        if incoming_empty_with_remote_err {
            let changed = self.refreshing || self.remote_error != incoming.remote_error;
            self.remote_error = incoming.remote_error;
            self.last_refreshed_epoch_secs = incoming.last_refreshed_epoch_secs;
            self.refreshing = false;
            return changed;
        }

        let changed = self.refreshing
            || (self.last_refreshed_epoch_secs.is_none()
                && incoming.last_refreshed_epoch_secs.is_some())
            || !self.content_eq(&incoming);
        *self = incoming;
        changed
    }
}

/// Returns `true` when `path` has a Windows CLI executable extension (`.exe`, `.com`, `.cmd`, `.bat`).
#[cfg(any(target_os = "windows", test))]
fn is_windows_runnable_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("exe")
                || ext.eq_ignore_ascii_case("com")
                || ext.eq_ignore_ascii_case("cmd")
                || ext.eq_ignore_ascii_case("bat")
        })
}

/// Returns `true` when `path` is a Windows batch script (`.cmd` or `.bat`) that requires `cmd.exe`
/// when spawned via `CreateProcessW` with an explicit application path.
#[cfg(any(target_os = "windows", test))]
pub(crate) fn is_windows_batch_script(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("cmd") || ext.eq_ignore_ascii_case("bat"))
}

/// Returns `true` when `path` begins with the Win32/DOS PE magic header (`MZ`), excluding POSIX
/// `#!/usr/bin/env sh` wrapper scripts (such as Docker Desktop's WSL2/Git-Bash `resources\bin\docker`).
#[cfg(any(target_os = "windows", test))]
fn is_windows_pe_binary(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic).is_ok() && magic == *b"MZ"
}

#[cfg(any(target_os = "windows", test))]
fn append_extension(base: &Path, ext: &str) -> PathBuf {
    let mut os: OsString = base.as_os_str().to_os_string();
    os.push(ext);
    PathBuf::from(os)
}

#[cfg(any(target_os = "windows", test))]
fn probe_with_extension(base: &Path, lower_ext: &str) -> Option<PathBuf> {
    let lower_candidate = append_extension(base, lower_ext);
    if lower_candidate.is_file() {
        return Some(lower_candidate);
    }
    let upper_ext = lower_ext.to_ascii_uppercase();
    if upper_ext != lower_ext {
        let upper_candidate = append_extension(base, &upper_ext);
        if upper_candidate.is_file() {
            return Some(upper_candidate);
        }
    }
    None
}

/// Filters `PATHEXT` down to Windows runnable CLI extensions, preferring native executables
/// (`.exe`, `.com`) over batch wrappers (`.cmd`, `.bat`) while ignoring non-CLI WSH extensions
/// (`.vbs`, `.js`, `.msc`, etc.).
#[cfg(any(target_os = "windows", test))]
fn windows_runnable_extensions(pathext: Option<&str>) -> Vec<String> {
    let raw = pathext.unwrap_or(".EXE;.COM;.CMD;.BAT");
    let mut native = Vec::new();
    let mut batch = Vec::new();
    for token in raw.split(';') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = if trimmed.starts_with('.') {
            trimmed.to_ascii_lowercase()
        } else {
            format!(".{}", trimmed.to_ascii_lowercase())
        };
        match lower.as_str() {
            ".exe" | ".com" if !native.contains(&lower) => {
                native.push(lower);
            }
            ".cmd" | ".bat" if !batch.contains(&lower) => {
                batch.push(lower);
            }
            _ => {}
        }
    }
    native.extend(batch);
    if native.is_empty() {
        vec![
            ".exe".to_string(),
            ".com".to_string(),
            ".cmd".to_string(),
            ".bat".to_string(),
        ]
    } else {
        native
    }
}

#[cfg(any(target_os = "windows", test))]
fn resolve_binary_windows(
    binary: &str,
    path_dirs: &[PathBuf],
    pathext: Option<&str>,
) -> Option<PathBuf> {
    let trimmed = binary.trim();
    if trimmed.is_empty() {
        return None;
    }

    let exts = windows_runnable_extensions(pathext);
    let direct = Path::new(trimmed);
    let is_direct_path = trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains(':');
    if is_direct_path {
        if is_windows_runnable_extension(direct) {
            return direct.is_file().then(|| direct.to_path_buf());
        }
        for ext in &exts {
            if let Some(found) = probe_with_extension(direct, ext) {
                return Some(found);
            }
        }
        return (direct.is_file() && is_windows_pe_binary(direct)).then(|| direct.to_path_buf());
    }

    if is_windows_runnable_extension(direct) {
        for dir in path_dirs {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(trimmed);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        return None;
    }

    // Pass 1: standard Windows PATHEXT resolution (native `.exe`/`.com` before `.cmd`/`.bat`).
    // Prevents extensionless POSIX shell shims such as Docker Desktop's WSL2/Git-Bash
    // `resources\bin\docker` wrapper from shadowing `docker.exe`.
    for dir in path_dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let base = dir.join(trimmed);
        for ext in &exts {
            if let Some(found) = probe_with_extension(&base, ext) {
                return Some(found);
            }
        }
    }

    // Pass 2: last-resort fallback for an extensionless Win32 PE binary (`MZ` header) on PATH.
    for dir in path_dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(trimmed);
        if candidate.is_file() && is_windows_pe_binary(&candidate) {
            return Some(candidate);
        }
    }

    None
}

/// Checks whether `binary` resolves to an existing executable file (direct path or via `PATH`).
///
/// On Windows, resolves runnable `PATHEXT` binaries (`.exe`, `.com`, `.cmd`, `.bat`, preferring
/// native Win32 binaries over batch scripts) before considering extensionless PE files so POSIX
/// shims such as Docker Desktop's WSL2/Git-Bash `resources\bin\docker` wrapper never shadow
/// `docker.exe`.
pub fn detect_binary_on_path(binary: &str) -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let path_dirs: Vec<PathBuf> = std::env::var_os("PATH")
            .map_or_default(|path_var| std::env::split_paths(&path_var).collect());
        let pathext = std::env::var("PATHEXT").ok();
        resolve_binary_windows(binary, &path_dirs, pathext.as_deref())
    }
    #[cfg(not(target_os = "windows"))]
    {
        let trimmed = binary.trim();
        if trimmed.is_empty() {
            return None;
        }

        let direct = Path::new(trimmed);
        if trimmed.contains('/') {
            return direct.is_file().then(|| direct.to_path_buf());
        }

        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(trimmed);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    }
}

/// Parses `docker ps -a --format json` (NDJSON lines or JSON array) and
/// `podman ps -a --format json` (JSON array or NDJSON lines) into structured [`ContainerInfo`]s.
pub fn parse_containers_json(
    runtime: ContainerRuntime,
    raw: &str,
) -> Result<Vec<ContainerInfo>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" || trimmed == "[]" {
        return Ok(Vec::new());
    }

    let objects: Vec<Value> = if trimmed.starts_with('[') {
        match serde_json::from_str::<Value>(trimmed) {
            Ok(Value::Array(arr)) => arr,
            Ok(Value::Null) => Vec::new(),
            Ok(obj @ Value::Object(_)) => vec![obj],
            Ok(_) => return Err("unexpected JSON root type for container list".to_string()),
            Err(err) => return Err(format!("failed to parse container JSON array: {err}")),
        }
    } else {
        // Docker CLI emits NDJSON (one JSON object per line), though single-object JSON is also valid.
        let mut parsed = Vec::new();
        for (line_idx, line) in trimmed.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let val: Value = serde_json::from_str(line).map_err(|err| {
                format!(
                    "failed to parse container NDJSON line {}: {err}",
                    line_idx + 1
                )
            })?;
            match val {
                Value::Object(_) => parsed.push(val),
                Value::Array(arr) => parsed.extend(arr),
                Value::Null => {}
                _ => {
                    return Err(format!(
                        "unexpected JSON value on line {} of container list",
                        line_idx + 1
                    ));
                }
            }
        }
        parsed
    };

    let mut containers = Vec::with_capacity(objects.len());
    for obj in objects {
        if let Some(info) = parse_single_container_value(runtime, &obj) {
            containers.push(info);
        }
    }

    // Running containers first, then compose project, then alphabetical name.
    containers.sort_by(|a, b| {
        (!a.state.is_running())
            .cmp(&(!b.state.is_running()))
            .then_with(|| a.compose_project.cmp(&b.compose_project))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
    });

    Ok(containers)
}

fn parse_single_container_value(runtime: ContainerRuntime, obj: &Value) -> Option<ContainerInfo> {
    let map = obj.as_object()?;
    let id = get_str_any(map, &["ID", "Id", "id"]).unwrap_or_default();
    let short_id: String = id.chars().take(12).collect();

    let name = extract_container_name(map).unwrap_or_else(|| short_id.clone());
    if id.is_empty() && name.is_empty() {
        return None;
    }

    let image = get_str_any(map, &["Image", "image"]).unwrap_or_default();
    let status = get_str_any(map, &["Status", "status"]).unwrap_or_default();
    let state_raw = get_str_any(map, &["State", "state"]).unwrap_or_else(|| status.clone());
    let state = ContainerState::from_raw(&state_raw);
    let ports = extract_ports(map.get("Ports").or_else(|| map.get("ports")));
    let compose_project = extract_compose_project(map.get("Labels").or_else(|| map.get("labels")));

    Some(ContainerInfo {
        runtime,
        id,
        short_id,
        name,
        image,
        status,
        state,
        ports,
        compose_project,
    })
}

fn get_str_any(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for &key in keys {
        if let Some(val) = map.get(key)
            && let Some(s) = val.as_str()
        {
            let trimmed = s.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_container_name(map: &serde_json::Map<String, Value>) -> Option<String> {
    let val = map
        .get("Names")
        .or_else(|| map.get("names"))
        .or_else(|| map.get("Name"))
        .or_else(|| map.get("name"))?;
    match val {
        Value::String(s) => {
            let first = s
                .split(',')
                .next()
                .unwrap_or(s)
                .trim()
                .trim_start_matches('/');
            (!first.is_empty()).then(|| first.to_string())
        }
        Value::Array(arr) => arr.iter().find_map(|item| {
            let s = item.as_str()?.trim().trim_start_matches('/');
            (!s.is_empty()).then(|| s.to_string())
        }),
        _ => None,
    }
}

fn extract_ports(val: Option<&Value>) -> Vec<String> {
    let Some(val) = val else {
        return Vec::new();
    };
    match val {
        Value::String(s) => s
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(ToString::to_string)
            .collect(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(|item| match item {
                Value::String(s) => {
                    let t = s.trim();
                    (!t.is_empty()).then(|| t.to_string())
                }
                Value::Object(m) => {
                    let host_ip = m.get("host_ip").and_then(Value::as_str).unwrap_or("");
                    let host_port = m
                        .get("host_port")
                        .and_then(Value::as_u64)
                        .or_else(|| m.get("PublicPort").and_then(Value::as_u64));
                    let container_port = m
                        .get("container_port")
                        .and_then(Value::as_u64)
                        .or_else(|| m.get("PrivatePort").and_then(Value::as_u64))?;
                    let proto = m
                        .get("protocol")
                        .or_else(|| m.get("Type"))
                        .and_then(Value::as_str)
                        .unwrap_or("tcp");
                    let range = m.get("range").and_then(Value::as_u64).unwrap_or(1);
                    let c_end = if range > 1 {
                        format!("{container_port}-{}", container_port + range - 1)
                    } else {
                        container_port.to_string()
                    };
                    if let Some(hp) = host_port
                        && hp > 0
                    {
                        let prefix = if host_ip.is_empty() {
                            format!("{hp}")
                        } else {
                            format!("{host_ip}:{hp}")
                        };
                        Some(format!("{prefix}->{c_end}/{proto}"))
                    } else {
                        Some(format!("{c_end}/{proto}"))
                    }
                }
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn extract_compose_project(val: Option<&Value>) -> Option<String> {
    let val = val?;
    match val {
        Value::Object(map) => {
            for key in ["com.docker.compose.project", "io.podman.compose.project"] {
                if let Some(s) = map.get(key).and_then(Value::as_str) {
                    let t = s.trim();
                    if !t.is_empty() {
                        return Some(t.to_string());
                    }
                }
            }
            None
        }
        Value::String(raw) => {
            for entry in raw.split(',') {
                if let Some((k, v)) = entry.split_once('=') {
                    let k = k.trim();
                    if k == "com.docker.compose.project" || k == "io.podman.compose.project" {
                        let v = v.trim();
                        if !v.is_empty() {
                            return Some(v.to_string());
                        }
                    }
                }
            }
            None
        }
        _ => None,
    }
}

/// Parses `kubectl config get-contexts` output (with or without the table header row).
pub fn parse_kubectl_contexts(raw: &str) -> Vec<KubeContext> {
    let mut contexts = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("CURRENT") && trimmed.contains("CLUSTER") {
            continue;
        }

        let (is_current, remainder) = if let Some(rest) = trimmed.strip_prefix('*') {
            (true, rest.trim())
        } else {
            (false, trimmed)
        };

        let parts: Vec<&str> = remainder.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }
        let name = parts[0].to_string();
        let cluster = parts.get(1).copied().unwrap_or_default().to_string();
        let auth_info = parts.get(2).copied().unwrap_or_default().to_string();
        let namespace = parts
            .get(3)
            .copied()
            .filter(|ns| !ns.is_empty())
            .map(ToString::to_string);

        contexts.push(KubeContext {
            name,
            cluster,
            auth_info,
            namespace,
            is_current,
        });
    }
    contexts
}

/// Parses `kubectl config view -o json` into structured [`KubeContext`] entries.
pub fn parse_kubectl_config_json(raw: &str) -> Result<Vec<KubeContext>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }
    let root: Value = serde_json::from_str(trimmed)
        .map_err(|err| format!("failed to parse kubeconfig JSON: {err}"))?;
    let current = root
        .get("current-context")
        .and_then(Value::as_str)
        .unwrap_or("");
    let Some(items) = root.get("contexts").and_then(Value::as_array) else {
        return Ok(Vec::new());
    };

    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(name) = item.get("name").and_then(Value::as_str) else {
            continue;
        };
        let ctx_obj = item.get("context").and_then(Value::as_object);
        let cluster = ctx_obj
            .and_then(|c| c.get("cluster"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let auth_info = ctx_obj
            .and_then(|c| c.get("user"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let namespace = ctx_obj
            .and_then(|c| c.get("namespace"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|ns| !ns.is_empty())
            .map(ToString::to_string);
        out.push(KubeContext {
            name: name.to_string(),
            cluster,
            auth_info,
            namespace,
            is_current: !current.is_empty() && current == name,
        });
    }
    Ok(out)
}

/// Parses `kubectl get pods -o json` output into structured [`KubePodInfo`] entries.
pub fn parse_kubectl_pods_json(context: &str, raw: &str) -> Result<Vec<KubePodInfo>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return Ok(Vec::new());
    }

    let root: Value = serde_json::from_str(trimmed)
        .map_err(|err| format!("failed to parse kubectl pods JSON: {err}"))?;
    let items: Vec<&Value> = if let Some(arr) = root.get("items").and_then(Value::as_array) {
        arr.iter().collect()
    } else if root.get("kind").and_then(Value::as_str) == Some("Pod") {
        vec![&root]
    } else {
        Vec::new()
    };

    let mut pods = Vec::with_capacity(items.len());
    for item in items {
        let meta = item.get("metadata").and_then(Value::as_object);
        let Some(pod_name) = meta.and_then(|m| m.get("name")).and_then(Value::as_str) else {
            continue;
        };
        let namespace = meta
            .and_then(|m| m.get("namespace"))
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_string();

        let spec = item.get("spec").and_then(Value::as_object);
        let node = spec
            .and_then(|s| s.get("nodeName"))
            .and_then(Value::as_str)
            .filter(|n| !n.trim().is_empty())
            .map(ToString::to_string);

        let mut containers: Vec<String> = spec
            .and_then(|s| s.get("containers"))
            .and_then(Value::as_array)
            .map_or_default(|arr| {
                arr.iter()
                    .filter_map(|c| {
                        c.get("name")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    })
                    .collect()
            });

        let status = item.get("status").and_then(Value::as_object);
        let phase_raw = status
            .and_then(|s| s.get("phase"))
            .and_then(Value::as_str)
            .unwrap_or("Unknown");
        let phase = KubePodPhase::from_raw(phase_raw);

        let mut status_by_name: HashMap<String, KubeContainerStatus> = HashMap::new();
        if let Some(statuses) = status
            .and_then(|s| s.get("containerStatuses"))
            .and_then(Value::as_array)
        {
            for st in statuses {
                let Some(cname) = st.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let ready = st.get("ready").and_then(Value::as_bool).unwrap_or(false);
                let state_desc = extract_kube_container_state(st.get("state"));
                status_by_name.insert(
                    cname.to_string(),
                    KubeContainerStatus {
                        name: cname.to_string(),
                        ready,
                        state: state_desc,
                    },
                );
                if !containers.iter().any(|c| c == cname) {
                    containers.push(cname.to_string());
                }
            }
        }

        let container_statuses: Vec<KubeContainerStatus> = containers
            .iter()
            .map(|cname| {
                status_by_name
                    .remove(cname)
                    .unwrap_or_else(|| KubeContainerStatus {
                        name: cname.clone(),
                        ready: false,
                        state: phase_raw.to_string(),
                    })
            })
            .collect();

        let ready_count = container_statuses.iter().filter(|c| c.ready).count();
        let total_count = containers.len().max(container_statuses.len());
        let ready = format!("{ready_count}/{total_count}");

        pods.push(KubePodInfo {
            context: context.to_string(),
            namespace,
            pod: pod_name.to_string(),
            containers,
            container_statuses,
            phase,
            ready,
            node,
        });
    }

    pods.sort_by(|a, b| {
        (!a.phase.is_running())
            .cmp(&(!b.phase.is_running()))
            .then_with(|| a.namespace.cmp(&b.namespace))
            .then_with(|| a.pod.cmp(&b.pod))
    });

    Ok(pods)
}

fn extract_kube_container_state(state_val: Option<&Value>) -> String {
    let Some(obj) = state_val.and_then(Value::as_object) else {
        return "Unknown".to_string();
    };
    if obj.contains_key("running") {
        return "Running".to_string();
    }
    if let Some(waiting) = obj.get("waiting").and_then(Value::as_object) {
        return waiting
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("Waiting")
            .to_string();
    }
    if let Some(terminated) = obj.get("terminated").and_then(Value::as_object) {
        return terminated
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("Terminated")
            .to_string();
    }
    "Unknown".to_string()
}

/// Runs a non-blocking subprocess with bounded timeout and hidden console window on Windows.
async fn run_cli_capture(
    program: &Path,
    display_name: &str,
    args: &[&str],
) -> Result<String, String> {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);

    #[cfg(target_os = "windows")]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let output = tokio::time::timeout(CLI_PROBE_TIMEOUT, cmd.output())
        .await
        .map_err(|_| {
            format!(
                "{display_name} timed out after {}s",
                CLI_PROBE_TIMEOUT.as_secs()
            )
        })?
        .map_err(|err| format!("failed to run {display_name}: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first_line = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        return Err(if first_line.is_empty() {
            format!("{display_name} exited with status {}", output.status)
        } else {
            first_line.to_string()
        });
    }

    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

async fn discover_runtime(
    runtime: ContainerRuntime,
    binary: &str,
) -> (bool, Option<String>, Vec<ContainerInfo>) {
    let Some(resolved) = detect_binary_on_path(binary) else {
        return (false, None, Vec::new());
    };

    match run_cli_capture(&resolved, binary, &["ps", "-a", "--format", "json"]).await {
        Ok(stdout) => match parse_containers_json(runtime, &stdout) {
            Ok(list) => (true, None, list),
            Err(err) => (true, Some(err), Vec::new()),
        },
        Err(err) => (true, Some(err), Vec::new()),
    }
}

struct KubeDiscoveryOutcome {
    available: bool,
    error: Option<String>,
    contexts: Vec<KubeContext>,
    current_context: Option<String>,
    namespaces: Vec<String>,
    pods: Vec<KubePodInfo>,
}

async fn discover_kubernetes(config: &ContainersPluginConfig) -> KubeDiscoveryOutcome {
    let binary = config.kubectl_binary.trim();
    let Some(resolved) = detect_binary_on_path(binary) else {
        return KubeDiscoveryOutcome {
            available: false,
            error: None,
            contexts: Vec::new(),
            current_context: None,
            namespaces: Vec::new(),
            pods: Vec::new(),
        };
    };

    // Prefer JSON kubeconfig view; fall back to `get-contexts` if needed.
    let contexts = match run_cli_capture(&resolved, binary, &["config", "view", "-o", "json"]).await
    {
        Ok(json_out) => match parse_kubectl_config_json(&json_out) {
            Ok(ctxs) if !ctxs.is_empty() => ctxs,
            _ => match run_cli_capture(
                &resolved,
                binary,
                &["config", "get-contexts", "--no-headers"],
            )
            .await
            {
                Ok(text_out) => parse_kubectl_contexts(&text_out),
                Err(_) => Vec::new(),
            },
        },
        Err(_) => {
            match run_cli_capture(
                &resolved,
                binary,
                &["config", "get-contexts", "--no-headers"],
            )
            .await
            {
                Ok(text_out) => parse_kubectl_contexts(&text_out),
                Err(err) => {
                    return KubeDiscoveryOutcome {
                        available: true,
                        error: Some(err),
                        contexts: Vec::new(),
                        current_context: None,
                        namespaces: Vec::new(),
                        pods: Vec::new(),
                    };
                }
            }
        }
    };

    if contexts.is_empty() {
        return KubeDiscoveryOutcome {
            available: true,
            error: None,
            contexts,
            current_context: None,
            namespaces: Vec::new(),
            pods: Vec::new(),
        };
    }

    let current_context = config
        .selected_kube_context
        .as_deref()
        .filter(|sel| contexts.iter().any(|c| c.name == *sel))
        .map(ToString::to_string)
        .or_else(|| {
            contexts
                .iter()
                .find(|c| c.is_current)
                .map(|c| c.name.clone())
        })
        .or_else(|| contexts.first().map(|c| c.name.clone()));

    let active_ctx_name = current_context.clone().unwrap_or_default();
    let default_ctx_ns = contexts
        .iter()
        .find(|c| c.name == active_ctx_name)
        .map_or_else(
            || "default".to_string(),
            |c| c.effective_namespace().to_string(),
        );

    let mut pod_args: Vec<String> = Vec::new();
    if !active_ctx_name.is_empty()
        && let Ok(valid_ctx) = validate_identifier("context", &active_ctx_name)
    {
        pod_args.push("--context".to_string());
        pod_args.push(valid_ctx);
    }
    pod_args.push("get".to_string());
    pod_args.push("pods".to_string());
    if config.all_namespaces {
        pod_args.push("--all-namespaces".to_string());
    } else if let Some(ns) = config
        .selected_kube_namespace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && let Ok(valid_ns) = validate_identifier("namespace", ns)
    {
        pod_args.push("-n".to_string());
        pod_args.push(valid_ns);
    }
    pod_args.push("-o".to_string());
    pod_args.push("json".to_string());

    let pod_arg_refs: Vec<&str> = pod_args.iter().map(String::as_str).collect();
    let (pods, error) = match run_cli_capture(&resolved, binary, &pod_arg_refs).await {
        Ok(stdout) => match parse_kubectl_pods_json(&active_ctx_name, &stdout) {
            Ok(pods) => (pods, None),
            Err(err) => (Vec::new(), Some(err)),
        },
        Err(err) => (Vec::new(), Some(err)),
    };

    let mut ns_set: BTreeSet<String> = BTreeSet::new();
    ns_set.insert(default_ctx_ns);
    if let Some(sel) = config
        .selected_kube_namespace
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        ns_set.insert(sel.to_string());
    }
    for pod in &pods {
        if !pod.namespace.trim().is_empty() {
            ns_set.insert(pod.namespace.clone());
        }
    }

    KubeDiscoveryOutcome {
        available: true,
        error,
        contexts,
        current_context,
        namespaces: ns_set.into_iter().collect(),
        pods,
    }
}

/// Runs concurrent async discovery across Docker, Podman, nerdctl, and Kubernetes.
pub async fn discover_all(config: &ContainersPluginConfig) -> DiscoverySnapshot {
    let (
        (docker_available, docker_error, docker_containers),
        (podman_available, podman_error, podman_containers),
        (nerdctl_available, nerdctl_error, nerdctl_containers),
        kube,
    ) = tokio::join!(
        discover_runtime(ContainerRuntime::Docker, config.docker_binary.trim()),
        discover_runtime(ContainerRuntime::Podman, config.podman_binary.trim()),
        discover_runtime(ContainerRuntime::Nerdctl, config.nerdctl_binary.trim()),
        discover_kubernetes(config),
    );

    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .ok();

    DiscoverySnapshot {
        docker_available,
        docker_error,
        docker_containers,
        podman_available,
        podman_error,
        podman_containers,
        nerdctl_available,
        nerdctl_error,
        nerdctl_containers,
        kubectl_available: kube.available,
        kubectl_error: kube.error,
        kube_contexts: kube.contexts,
        current_context: kube.current_context,
        kube_namespaces: kube.namespaces,
        kube_pods: kube.pods,
        last_refreshed_epoch_secs: now_secs,
        refreshing: false,
        remote_error: None,
    }
}

/// Builds a single-line POSIX remote probe inspecting Docker and Podman containers.
///
/// Uses single-quoted `sh -c '...' _ <docker_bin> <podman_bin>` with no embedded newlines or
/// single quotes inside the body so `bash`, `zsh`, `dash`, `fish`, and `csh` login shells
/// execute it identically without premature variable or command-substitution expansion.
pub fn build_remote_oci_probe_command(docker_bin: &str, podman_bin: &str) -> String {
    build_remote_oci_probe_command_all(docker_bin, podman_bin, "nerdctl")
}

/// Builds a single-line POSIX remote probe inspecting Docker, Podman, and nerdctl containers.
pub fn build_remote_oci_probe_command_all(
    docker_bin: &str,
    podman_bin: &str,
    nerdctl_bin: &str,
) -> String {
    let docker = remote_binary_name(docker_bin, "docker");
    let podman = remote_binary_name(podman_bin, "podman");
    let nerdctl = remote_binary_name(nerdctl_bin, "nerdctl");
    format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; \
if command -v \"$1\" >/dev/null 2>&1; then \
if out=$(\"$1\" ps -a --format json 2>/dev/null); then \
printf \"{MARKER_DOCKER_OK}\\n%s\\n\" \"$out\"; \
else \
err=$(\"$1\" ps -a --format json 2>&1 >/dev/null); \
printf \"{MARKER_DOCKER_ERR}\\n%s\\n\" \"$err\"; \
fi; \
else printf \"{MARKER_DOCKER_MISSING}\\n\"; fi; \
if command -v \"$2\" >/dev/null 2>&1; then \
if out=$(\"$2\" ps -a --format json 2>/dev/null); then \
printf \"{MARKER_PODMAN_OK}\\n%s\\n\" \"$out\"; \
else \
err=$(\"$2\" ps -a --format json 2>&1 >/dev/null); \
printf \"{MARKER_PODMAN_ERR}\\n%s\\n\" \"$err\"; \
fi; \
else printf \"{MARKER_PODMAN_MISSING}\\n\"; fi; \
if command -v \"$3\" >/dev/null 2>&1; then \
if out=$(\"$3\" ps -a --format json 2>/dev/null); then \
printf \"{MARKER_NERDCTL_OK}\\n%s\\n\" \"$out\"; \
else \
err=$(\"$3\" ps -a --format json 2>&1 >/dev/null); \
printf \"{MARKER_NERDCTL_ERR}\\n%s\\n\" \"$err\"; \
fi; \
else printf \"{MARKER_NERDCTL_MISSING}\\n\"; fi' _ {} {} {}",
        shell_quote_posix(&docker),
        shell_quote_posix(&podman),
        shell_quote_posix(&nerdctl),
    )
}

/// Builds a single-line POSIX remote probe listing Kubernetes contexts via `kubectl`.
pub fn build_remote_kube_contexts_command(kubectl_bin: &str) -> String {
    let kubectl = remote_binary_name(kubectl_bin, "kubectl");
    format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; \
if ! command -v \"$1\" >/dev/null 2>&1; then printf \"{MARKER_K8S_MISSING}\\n\"; exit 0; fi; \
if out=$(\"$1\" config view -o json 2>/dev/null); then \
printf \"{MARKER_K8S_CFG_JSON}\\n%s\\n\" \"$out\"; \
elif out=$(\"$1\" config get-contexts --no-headers 2>/dev/null); then \
printf \"{MARKER_K8S_CFG_TEXT}\\n%s\\n\" \"$out\"; \
else \
err=$(\"$1\" config get-contexts --no-headers 2>&1 >/dev/null); \
printf \"{MARKER_K8S_CFG_ERR}\\n%s\\n\" \"$err\"; \
fi' _ {}",
        shell_quote_posix(&kubectl)
    )
}

/// Builds a validated single-line POSIX remote probe fetching Kubernetes pods as JSON.
pub fn build_remote_kube_pods_command(
    kubectl_bin: &str,
    context: Option<&str>,
    namespace: Option<&str>,
    all_namespaces: bool,
) -> Result<String, TransportError> {
    let kubectl = remote_binary_name(kubectl_bin, "kubectl");
    let mut argv: Vec<String> = vec![kubectl];
    if let Some(ctx) = context.map(str::trim).filter(|s| !s.is_empty()) {
        argv.push("--context".to_string());
        argv.push(validate_identifier("context", ctx)?);
    }
    argv.push("get".to_string());
    argv.push("pods".to_string());
    if all_namespaces {
        argv.push("--all-namespaces".to_string());
    } else if let Some(ns) = namespace.map(str::trim).filter(|s| !s.is_empty()) {
        argv.push("-n".to_string());
        argv.push(validate_identifier("namespace", ns)?);
    }
    argv.push("-o".to_string());
    argv.push("json".to_string());

    let quoted_args: String = argv
        .iter()
        .map(|a| shell_quote_posix(a))
        .collect::<Vec<_>>()
        .join(" ");

    Ok(format!(
        "sh -c 'PATH=\"$PATH:/usr/local/bin:/opt/homebrew/bin:/snap/bin:$HOME/.local/bin\"; export PATH; \
if out=$(\"$@\" 2>/dev/null); then \
printf \"{MARKER_K8S_PODS_OK}\\n%s\\n\" \"$out\"; \
else \
err=$(\"$@\" 2>&1 >/dev/null); \
printf \"{MARKER_K8S_PODS_ERR}\\n%s\\n\" \"$err\"; \
fi' _ {quoted_args}"
    ))
}

/// Parsed sections extracted from [`build_remote_oci_probe_command`] output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRemoteOciProbe {
    pub recognized: bool,
    pub docker_available: bool,
    pub docker_error: Option<String>,
    pub docker_containers: Vec<ContainerInfo>,
    pub podman_available: bool,
    pub podman_error: Option<String>,
    pub podman_containers: Vec<ContainerInfo>,
    pub nerdctl_available: bool,
    pub nerdctl_error: Option<String>,
    pub nerdctl_containers: Vec<ContainerInfo>,
}

/// Parses output emitted by [`build_remote_oci_probe_command`].
pub fn parse_remote_oci_probe(raw: &str) -> ParsedRemoteOciProbe {
    let sections = split_sentinel_sections(raw);
    let recognized = !sections.is_empty();

    let (docker_available, docker_error, docker_containers) = parse_oci_section(
        ContainerRuntime::Docker,
        &sections,
        MARKER_DOCKER_OK,
        MARKER_DOCKER_ERR,
    );
    let (podman_available, podman_error, podman_containers) = parse_oci_section(
        ContainerRuntime::Podman,
        &sections,
        MARKER_PODMAN_OK,
        MARKER_PODMAN_ERR,
    );
    let (nerdctl_available, nerdctl_error, nerdctl_containers) = parse_oci_section(
        ContainerRuntime::Nerdctl,
        &sections,
        MARKER_NERDCTL_OK,
        MARKER_NERDCTL_ERR,
    );

    ParsedRemoteOciProbe {
        recognized,
        docker_available,
        docker_error,
        docker_containers,
        podman_available,
        podman_error,
        podman_containers,
        nerdctl_available,
        nerdctl_error,
        nerdctl_containers,
    }
}

fn parse_oci_section(
    runtime: ContainerRuntime,
    sections: &HashMap<&str, String>,
    ok_marker: &str,
    err_marker: &str,
) -> (bool, Option<String>, Vec<ContainerInfo>) {
    if let Some(body) = sections.get(ok_marker) {
        match parse_containers_json(runtime, body) {
            Ok(list) => (true, None, list),
            Err(err) => (true, Some(err), Vec::new()),
        }
    } else if let Some(body) = sections.get(err_marker) {
        (
            true,
            Some(first_non_empty_line(body, "command failed")),
            Vec::new(),
        )
    } else {
        (false, None, Vec::new())
    }
}

/// Parses output emitted by [`build_remote_kube_contexts_command`].
///
/// Returns `(recognized, available, error, contexts)`.
pub fn parse_remote_kube_contexts_probe(
    raw: &str,
) -> (bool, bool, Option<String>, Vec<KubeContext>) {
    let sections = split_sentinel_sections(raw);
    if sections.is_empty() {
        return (false, false, None, Vec::new());
    }
    if sections.contains_key(MARKER_K8S_MISSING) {
        return (true, false, None, Vec::new());
    }
    if let Some(body) = sections.get(MARKER_K8S_CFG_JSON) {
        match parse_kubectl_config_json(body) {
            Ok(ctxs) => return (true, true, None, ctxs),
            Err(err) => return (true, true, Some(err), Vec::new()),
        }
    }
    if let Some(body) = sections.get(MARKER_K8S_CFG_TEXT) {
        return (true, true, None, parse_kubectl_contexts(body));
    }
    if let Some(body) = sections.get(MARKER_K8S_CFG_ERR) {
        return (
            true,
            true,
            Some(first_non_empty_line(body, "failed to read kubeconfig")),
            Vec::new(),
        );
    }
    (false, false, None, Vec::new())
}

/// Parses output emitted by [`build_remote_kube_pods_command`].
///
/// Returns `(recognized, pods, error)`.
pub fn parse_remote_kube_pods_probe(
    context: &str,
    raw: &str,
) -> (bool, Vec<KubePodInfo>, Option<String>) {
    let sections = split_sentinel_sections(raw);
    if sections.is_empty() {
        return (false, Vec::new(), None);
    }
    if let Some(body) = sections.get(MARKER_K8S_PODS_OK) {
        match parse_kubectl_pods_json(context, body) {
            Ok(pods) => (true, pods, None),
            Err(err) => (true, Vec::new(), Some(err)),
        }
    } else if let Some(body) = sections.get(MARKER_K8S_PODS_ERR) {
        (
            true,
            Vec::new(),
            Some(first_non_empty_line(body, "kubectl get pods failed")),
        )
    } else {
        (false, Vec::new(), None)
    }
}

fn split_sentinel_sections(raw: &str) -> HashMap<&str, String> {
    let mut sections: HashMap<&str, String> = HashMap::new();
    let mut current: Option<&str> = None;
    for line in raw.lines() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.starts_with(SENTINEL_PREFIX) && trimmed.ends_with("===") {
            let marker = match trimmed {
                MARKER_DOCKER_MISSING => Some(MARKER_DOCKER_MISSING),
                MARKER_DOCKER_OK => Some(MARKER_DOCKER_OK),
                MARKER_DOCKER_ERR => Some(MARKER_DOCKER_ERR),
                MARKER_PODMAN_MISSING => Some(MARKER_PODMAN_MISSING),
                MARKER_PODMAN_OK => Some(MARKER_PODMAN_OK),
                MARKER_PODMAN_ERR => Some(MARKER_PODMAN_ERR),
                MARKER_NERDCTL_MISSING => Some(MARKER_NERDCTL_MISSING),
                MARKER_NERDCTL_OK => Some(MARKER_NERDCTL_OK),
                MARKER_NERDCTL_ERR => Some(MARKER_NERDCTL_ERR),
                MARKER_K8S_MISSING => Some(MARKER_K8S_MISSING),
                MARKER_K8S_CFG_JSON => Some(MARKER_K8S_CFG_JSON),
                MARKER_K8S_CFG_TEXT => Some(MARKER_K8S_CFG_TEXT),
                MARKER_K8S_CFG_ERR => Some(MARKER_K8S_CFG_ERR),
                MARKER_K8S_PODS_OK => Some(MARKER_K8S_PODS_OK),
                MARKER_K8S_PODS_ERR => Some(MARKER_K8S_PODS_ERR),
                _ => None,
            };
            if let Some(m) = marker {
                current = Some(m);
                sections.entry(m).or_default();
                continue;
            }
        }
        if let Some(m) = current {
            let buf = sections.entry(m).or_default();
            if !buf.is_empty() {
                buf.push('\n');
            }
            buf.push_str(trimmed);
        }
    }
    sections
}

fn first_non_empty_line(text: &str, fallback: &str) -> String {
    text.lines()
        .find(|l| !l.trim().is_empty())
        .map_or_else(|| fallback.to_string(), |l| l.trim().to_string())
}

fn now_epoch_secs() -> Option<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .ok()
}

/// Runs non-blocking Docker, Podman, and Kubernetes discovery over a connected remote SSH session.
pub async fn discover_remote_all(
    session_id: SessionId,
    runner: &dyn RemoteCommandRunner,
    config: &ContainersPluginConfig,
    kube_selection: &RemoteKubeSelection,
) -> DiscoverySnapshot {
    if !runner.supports_session(session_id) {
        return DiscoverySnapshot {
            last_refreshed_epoch_secs: now_epoch_secs(),
            refreshing: false,
            remote_error: Some("remote session is not connected".to_string()),
            ..DiscoverySnapshot::default()
        };
    }

    let oci_cmd = build_remote_oci_probe_command_all(
        &config.docker_binary,
        &config.podman_binary,
        &config.nerdctl_binary,
    );
    let k8s_ctx_cmd = build_remote_kube_contexts_command(&config.kubectl_binary);

    let (oci_res, mut k8s_ctx_res) = tokio::join!(
        runner.exec(session_id, &oci_cmd, REMOTE_CLI_PROBE_TIMEOUT),
        runner.exec(session_id, &k8s_ctx_cmd, REMOTE_CLI_PROBE_TIMEOUT),
    );

    // Retry the Kubernetes probe sequentially once if the SSH server rejected concurrent channels
    // (e.g. strict `MaxSessions` limit).
    if oci_res.is_ok()
        && let Err(ref err) = k8s_ctx_res
        && err.to_string().to_ascii_lowercase().contains("channel")
    {
        k8s_ctx_res = runner
            .exec(session_id, &k8s_ctx_cmd, REMOTE_CLI_PROBE_TIMEOUT)
            .await;
    }

    let mut snap = DiscoverySnapshot::default();
    let mut any_recognized = false;
    let mut first_exec_error: Option<String> = None;

    match oci_res {
        Ok(stdout) => {
            let parsed = parse_remote_oci_probe(&stdout);
            if parsed.recognized {
                any_recognized = true;
            }
            snap.docker_available = parsed.docker_available;
            snap.docker_error = parsed.docker_error;
            snap.docker_containers = parsed.docker_containers;
            snap.podman_available = parsed.podman_available;
            snap.podman_error = parsed.podman_error;
            snap.podman_containers = parsed.podman_containers;
            snap.nerdctl_available = parsed.nerdctl_available;
            snap.nerdctl_error = parsed.nerdctl_error;
            snap.nerdctl_containers = parsed.nerdctl_containers;
        }
        Err(err) => {
            first_exec_error = Some(err.to_string());
        }
    }

    match k8s_ctx_res {
        Ok(stdout) => {
            let (recognized, available, err, contexts) = parse_remote_kube_contexts_probe(&stdout);
            if recognized {
                any_recognized = true;
            }
            snap.kubectl_available = available;
            snap.kubectl_error = err;
            snap.kube_contexts = contexts;
        }
        Err(err) => {
            if first_exec_error.is_none() {
                first_exec_error = Some(err.to_string());
            }
            snap.kubectl_error = Some(err.to_string());
        }
    }

    if snap.kubectl_available && !snap.kube_contexts.is_empty() {
        let current_context = kube_selection
            .selected_context
            .as_deref()
            .filter(|sel| snap.kube_contexts.iter().any(|c| c.name == *sel))
            .map(ToString::to_string)
            .or_else(|| {
                snap.kube_contexts
                    .iter()
                    .find(|c| c.is_current)
                    .map(|c| c.name.clone())
            })
            .or_else(|| snap.kube_contexts.first().map(|c| c.name.clone()));

        let active_ctx_name = current_context.clone().unwrap_or_default();
        let default_ctx_ns = snap
            .kube_contexts
            .iter()
            .find(|c| c.name == active_ctx_name)
            .map_or_else(
                || "default".to_string(),
                |c| c.effective_namespace().to_string(),
            );

        match build_remote_kube_pods_command(
            &config.kubectl_binary,
            (!active_ctx_name.is_empty()).then_some(active_ctx_name.as_str()),
            kube_selection.selected_namespace.as_deref(),
            kube_selection.all_namespaces,
        ) {
            Ok(pods_cmd) => match runner
                .exec(session_id, &pods_cmd, REMOTE_CLI_PROBE_TIMEOUT)
                .await
            {
                Ok(stdout) => {
                    let (recognized, pods, err) =
                        parse_remote_kube_pods_probe(&active_ctx_name, &stdout);
                    if recognized {
                        any_recognized = true;
                        snap.kube_pods = pods;
                        snap.kubectl_error = err;
                    } else {
                        snap.kubectl_error =
                            Some("unexpected remote kubectl output format".to_string());
                    }
                }
                Err(err) => {
                    snap.kubectl_error = Some(err.to_string());
                }
            },
            Err(err) => {
                snap.kubectl_error = Some(err.to_string());
            }
        }

        let mut ns_set: BTreeSet<String> = BTreeSet::new();
        ns_set.insert(default_ctx_ns);
        if let Some(sel) = kube_selection
            .selected_namespace
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ns_set.insert(sel.to_string());
        }
        for pod in &snap.kube_pods {
            if !pod.namespace.trim().is_empty() {
                ns_set.insert(pod.namespace.clone());
            }
        }
        snap.current_context = current_context;
        snap.kube_namespaces = ns_set.into_iter().collect();
    }

    if !any_recognized {
        snap.remote_error = first_exec_error.or_else(|| {
            Some("remote host did not return POSIX container probe output".to_string())
        });
    }

    snap.last_refreshed_epoch_secs = now_epoch_secs();
    snap.refreshing = false;
    snap
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_ndjson_with_compose_labels_and_ports() {
        let raw = r#"
{"ID":"a1b2c3d4e5f678901234","Names":"my-api","Image":"ghcr.io/org/api:1.4","Status":"Up 3 hours","State":"running","Ports":"0.0.0.0:8080->8080/tcp, :::8080->8080/tcp","Labels":"com.docker.compose.project=billing,com.docker.compose.service=api"}
{"ID":"ff001122334455667788","Names":"/redis-cache","Image":"redis:7-alpine","Status":"Exited (0) 2 days ago","State":"exited","Ports":"","Labels":"com.docker.compose.project=billing"}
"#;
        let parsed = parse_containers_json(ContainerRuntime::Docker, raw).unwrap();
        assert_eq!(parsed.len(), 2);

        // Running container sorted first
        assert_eq!(parsed[0].runtime, ContainerRuntime::Docker);
        assert_eq!(parsed[0].short_id, "a1b2c3d4e5f6");
        assert_eq!(parsed[0].name, "my-api");
        assert_eq!(parsed[0].image, "ghcr.io/org/api:1.4");
        assert_eq!(parsed[0].state, ContainerState::Running);
        assert_eq!(parsed[0].compose_project.as_deref(), Some("billing"));
        assert_eq!(
            parsed[0].ports,
            vec!["0.0.0.0:8080->8080/tcp", ":::8080->8080/tcp"]
        );

        assert_eq!(parsed[1].name, "redis-cache");
        assert_eq!(parsed[1].state, ContainerState::Exited);
        assert_eq!(parsed[1].compose_project.as_deref(), Some("billing"));
    }

    #[test]
    fn parses_podman_json_array_with_structured_ports_and_labels_map() {
        let raw = r#"[
  {
    "Id": "99887766554433221100aabbccddeeff",
    "Names": ["postgres-dev"],
    "Image": "docker.io/library/postgres:16",
    "State": "running",
    "Status": "Up 12 minutes",
    "Ports": [
      {"host_ip": "127.0.0.1", "host_port": 5432, "container_port": 5432, "protocol": "tcp", "range": 1}
    ],
    "Labels": {
      "io.podman.compose.project": "local-stack"
    }
  },
  {
    "Id": "11223344556677889900",
    "Names": ["paused-worker"],
    "Image": "alpine:3.20",
    "State": "paused",
    "Status": "Up 4 minutes (Paused)",
    "Ports": [],
    "Labels": null
  }
]"#;
        let parsed = parse_containers_json(ContainerRuntime::Podman, raw).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].runtime, ContainerRuntime::Podman);
        assert_eq!(parsed[0].name, "postgres-dev");
        assert_eq!(parsed[0].short_id, "998877665544");
        assert_eq!(parsed[0].state, ContainerState::Running);
        assert_eq!(parsed[0].ports, vec!["127.0.0.1:5432->5432/tcp"]);
        assert_eq!(parsed[0].compose_project.as_deref(), Some("local-stack"));

        assert_eq!(parsed[1].name, "paused-worker");
        assert_eq!(parsed[1].state, ContainerState::Paused);
        assert!(parsed[1].compose_project.is_none());
    }

    #[test]
    fn parses_empty_or_null_container_lists_gracefully() {
        assert_eq!(
            parse_containers_json(ContainerRuntime::Docker, "").unwrap(),
            Vec::new()
        );
        assert_eq!(
            parse_containers_json(ContainerRuntime::Podman, "null").unwrap(),
            Vec::new()
        );
        assert_eq!(
            parse_containers_json(ContainerRuntime::Podman, "[]").unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn parses_kubectl_contexts_table_and_json() {
        let table = "\
CURRENT   NAME            CLUSTER         AUTHINFO        NAMESPACE
*         prod-us-east    eks-prod        prod-admin      payments
          dev-minikube    minikube        minikube
";
        let ctxs = parse_kubectl_contexts(table);
        assert_eq!(ctxs.len(), 2);
        assert!(ctxs[0].is_current);
        assert_eq!(ctxs[0].name, "prod-us-east");
        assert_eq!(ctxs[0].cluster, "eks-prod");
        assert_eq!(ctxs[0].namespace.as_deref(), Some("payments"));

        assert!(!ctxs[1].is_current);
        assert_eq!(ctxs[1].name, "dev-minikube");
        assert_eq!(ctxs[1].namespace, None);
        assert_eq!(ctxs[1].effective_namespace(), "default");

        let json_raw = r#"{
            "current-context": "staging-eu",
            "contexts": [
                {"name": "staging-eu", "context": {"cluster": "gke-stg", "user": "ops", "namespace": "core"}},
                {"name": "local-kind", "context": {"cluster": "kind", "user": "kind"}}
            ]
        }"#;
        let json_ctxs = parse_kubectl_config_json(json_raw).unwrap();
        assert_eq!(json_ctxs.len(), 2);
        assert!(json_ctxs[0].is_current);
        assert_eq!(json_ctxs[0].namespace.as_deref(), Some("core"));
        assert!(!json_ctxs[1].is_current);
        assert_eq!(json_ctxs[1].effective_namespace(), "default");
    }

    #[test]
    fn parses_kubectl_pods_json_including_multi_container_pods() {
        let raw = r#"{
          "apiVersion": "v1",
          "kind": "List",
          "items": [
            {
              "metadata": {"name": "checkout-7b9f8", "namespace": "payments"},
              "spec": {
                "nodeName": "ip-10-0-1-12",
                "containers": [{"name": "app"}, {"name": "envoy-sidecar"}]
              },
              "status": {
                "phase": "Running",
                "containerStatuses": [
                  {"name": "app", "ready": true, "state": {"running": {"startedAt": "2026-01-01T00:00:00Z"}}},
                  {"name": "envoy-sidecar", "ready": true, "state": {"running": {"startedAt": "2026-01-01T00:00:01Z"}}}
                ]
              }
            },
            {
              "metadata": {"name": "worker-0", "namespace": "batch"},
              "spec": {
                "nodeName": "ip-10-0-1-15",
                "containers": [{"name": "worker"}]
              },
              "status": {
                "phase": "Pending",
                "containerStatuses": [
                  {"name": "worker", "ready": false, "state": {"waiting": {"reason": "ContainerCreating"}}}
                ]
              }
            }
          ]
        }"#;
        let pods = parse_kubectl_pods_json("prod-eks", raw).unwrap();
        assert_eq!(pods.len(), 2);
        assert_eq!(pods[0].context, "prod-eks");
        assert_eq!(pods[0].namespace, "payments");
        assert_eq!(pods[0].pod, "checkout-7b9f8");
        assert_eq!(pods[0].containers, vec!["app", "envoy-sidecar"]);
        assert_eq!(pods[0].phase, KubePodPhase::Running);
        assert_eq!(pods[0].ready, "2/2");
        assert_eq!(pods[0].node.as_deref(), Some("ip-10-0-1-12"));

        assert_eq!(pods[1].pod, "worker-0");
        assert_eq!(pods[1].phase, KubePodPhase::Pending);
        assert_eq!(pods[1].ready, "0/1");
        assert_eq!(pods[1].container_statuses[0].state, "ContainerCreating");
    }

    #[tokio::test]
    async fn discover_all_gracefully_handles_missing_clis() {
        let cfg = ContainersPluginConfig {
            docker_binary: "pawsh-nonexistent-docker-bin-9999".to_string(),
            podman_binary: "pawsh-nonexistent-podman-bin-9999".to_string(),
            nerdctl_binary: "pawsh-nonexistent-nerdctl-bin-9999".to_string(),
            kubectl_binary: "pawsh-nonexistent-kubectl-bin-9999".to_string(),
            ..ContainersPluginConfig::default()
        };
        let snap = discover_all(&cfg).await;
        assert!(!snap.docker_available);
        assert!(!snap.podman_available);
        assert!(!snap.nerdctl_available);
        assert!(!snap.kubectl_available);
        assert!(snap.docker_error.is_none());
        assert!(snap.podman_error.is_none());
        assert!(snap.kubectl_error.is_none());
        assert_eq!(snap.total_items(), 0);
        assert!(snap.last_refreshed_epoch_secs.is_some());
    }

    struct MockRemoteRunner {
        supported: Option<SessionId>,
        handler: Box<dyn Fn(&str) -> Result<String, TransportError> + Send + Sync>,
    }

    impl RemoteCommandRunner for MockRemoteRunner {
        fn supports_session(&self, session_id: SessionId) -> bool {
            self.supported == Some(session_id)
        }

        fn exec<'a>(
            &'a self,
            _session_id: SessionId,
            command: &'a str,
            _timeout: Duration,
        ) -> std::pin::Pin<Box<dyn Future<Output = Result<String, TransportError>> + Send + 'a>>
        {
            let res = (self.handler)(command);
            Box::pin(async move { res })
        }
    }

    #[tokio::test]
    async fn discover_remote_all_parses_oci_and_kube_with_per_session_selection() {
        let sid = SessionId::new();
        let runner = MockRemoteRunner {
            supported: Some(sid),
            handler: Box::new(|cmd| {
                if cmd.contains(MARKER_DOCKER_OK) {
                    Ok(format!(
                        "{MARKER_DOCKER_OK}\n\
{{\"ID\":\"1122334455667788\",\"Names\":\"edge-proxy\",\"Image\":\"nginx:1.27\",\"Status\":\"Up 2h\",\"State\":\"running\",\"Ports\":\"80->80/tcp\",\"Labels\":\"\"}}\n\
{MARKER_PODMAN_ERR}\n\
permission denied connecting to podman socket\n"
                    ))
                } else if cmd.contains(MARKER_K8S_CFG_JSON) {
                    Ok(format!(
                        "{MARKER_K8S_CFG_JSON}\n\
{{\"current-context\":\"dev\",\"contexts\":[\
{{\"name\":\"dev\",\"context\":{{\"cluster\":\"c1\",\"user\":\"u1\",\"namespace\":\"default\"}}}},\
{{\"name\":\"prod\",\"context\":{{\"cluster\":\"c2\",\"user\":\"u2\",\"namespace\":\"core\"}}}}\
]}}\n"
                    ))
                } else if cmd.contains(MARKER_K8S_PODS_OK) {
                    assert!(cmd.contains("--context prod"));
                    assert!(cmd.contains("-n billing"));
                    Ok(format!(
                        "{MARKER_K8S_PODS_OK}\n\
{{\"apiVersion\":\"v1\",\"kind\":\"List\",\"items\":[{{\"metadata\":{{\"name\":\"api-0\",\"namespace\":\"billing\"}},\"spec\":{{\"containers\":[{{\"name\":\"app\"}}]}},\"status\":{{\"phase\":\"Running\",\"containerStatuses\":[{{\"name\":\"app\",\"ready\":true,\"state\":{{\"running\":{{}}}}}}]}}}}]}}\n"
                    ))
                } else {
                    Err(TransportError::ConnectionFailed(format!(
                        "unexpected cmd: {cmd}"
                    )))
                }
            }),
        };

        let cfg = ContainersPluginConfig::default();
        let sel = RemoteKubeSelection {
            selected_context: Some("prod".to_string()),
            selected_namespace: Some("billing".to_string()),
            all_namespaces: false,
        };
        let snap = discover_remote_all(sid, &runner, &cfg, &sel).await;
        assert!(snap.remote_error.is_none());
        assert!(snap.docker_available);
        assert!(snap.docker_error.is_none());
        assert_eq!(snap.docker_containers.len(), 1);
        assert_eq!(snap.docker_containers[0].name, "edge-proxy");
        assert!(snap.podman_available);
        assert_eq!(
            snap.podman_error.as_deref(),
            Some("permission denied connecting to podman socket")
        );
        assert!(snap.kubectl_available);
        assert!(snap.kubectl_error.is_none());
        assert_eq!(snap.current_context.as_deref(), Some("prod"));
        assert_eq!(snap.kube_pods.len(), 1);
        assert_eq!(snap.kube_pods[0].pod, "api-0");
        assert_eq!(snap.kube_pods[0].context, "prod");
        assert!(snap.kube_namespaces.contains(&"core".to_string()));
        assert!(snap.kube_namespaces.contains(&"billing".to_string()));
    }

    #[tokio::test]
    async fn discover_remote_all_handles_disconnected_missing_and_non_posix() {
        let sid = SessionId::new();
        let cfg = ContainersPluginConfig::default();
        let sel = RemoteKubeSelection::default();

        // Disconnected session
        let offline = MockRemoteRunner {
            supported: None,
            handler: Box::new(|_| Ok(String::new())),
        };
        let snap_off = discover_remote_all(sid, &offline, &cfg, &sel).await;
        assert!(snap_off.remote_error.is_some());

        // Non-POSIX remote output (no sentinel markers)
        let non_posix = MockRemoteRunner {
            supported: Some(sid),
            handler: Box::new(|_| Ok("PowerShell output without markers".to_string())),
        };
        let snap_np = discover_remote_all(sid, &non_posix, &cfg, &sel).await;
        assert!(snap_np.remote_error.is_some());

        // All runtimes missing (recognized markers, no error)
        let missing = MockRemoteRunner {
            supported: Some(sid),
            handler: Box::new(|cmd| {
                if cmd.contains(MARKER_DOCKER_MISSING) {
                    Ok(format!(
                        "{MARKER_DOCKER_MISSING}\n{MARKER_PODMAN_MISSING}\n"
                    ))
                } else {
                    Ok(format!("{MARKER_K8S_MISSING}\n"))
                }
            }),
        };
        let snap_miss = discover_remote_all(sid, &missing, &cfg, &sel).await;
        assert!(snap_miss.remote_error.is_none());
        assert_eq!(snap_miss.total_items(), 0);
        assert!(!snap_miss.docker_available);
        assert!(!snap_miss.podman_available);
        assert!(!snap_miss.kubectl_available);

        // Probe commands wrap bodies in single quotes with no embedded newlines.
        let oci = build_remote_oci_probe_command("docker", "podman");
        assert!(oci.starts_with("sh -c 'PATH="));
        assert!(!oci.contains('\n'));
        let ctx_cmd = build_remote_kube_contexts_command("kubectl");
        assert!(ctx_cmd.starts_with("sh -c 'PATH="));
        assert!(!ctx_cmd.contains('\n'));
        let pods_cmd =
            build_remote_kube_pods_command("kubectl", Some("prod"), Some("core"), false).unwrap();
        assert!(pods_cmd.starts_with("sh -c 'PATH="));
        assert!(!pods_cmd.contains('\n'));
    }

    struct ScopedTempDir(PathBuf);

    impl ScopedTempDir {
        fn new(label: &str) -> Self {
            let unique = format!(
                "pawsh-containers-test-{label}-{}-{}",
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
    fn windows_binary_resolution_prefers_exe_over_docker_desktop_posix_shim() {
        let root = ScopedTempDir::new("win-resolve");
        let shim_only_dir = root.0.join("msys-bin");
        let desktop_dir = root.0.join("docker-desktop-bin");
        let batch_only_dir = root.0.join("batch-bin");
        let pe_only_dir = root.0.join("pe-only-bin");
        for d in [&shim_only_dir, &desktop_dir, &batch_only_dir, &pe_only_dir] {
            std::fs::create_dir_all(d).expect("create sub dir");
        }

        // Mimic Docker Desktop's `resources\bin`: extensionless POSIX WSL2/Git-Bash wrapper
        // sitting alongside the real Win32 `docker.exe`.
        let desktop_posix_shim = desktop_dir.join("docker");
        let desktop_exe = desktop_dir.join("docker.exe");
        std::fs::write(&desktop_posix_shim, b"#!/usr/bin/env sh\n# WSL2 wrapper\n")
            .expect("write posix shim");
        std::fs::write(&desktop_exe, b"MZ\x90\x00fake-pe").expect("write docker.exe");

        // Earlier PATH entry containing only a POSIX shim and a non-CLI `.js` file.
        std::fs::write(shim_only_dir.join("docker"), b"#!/usr/bin/env sh\n")
            .expect("write earlier shim");
        std::fs::write(shim_only_dir.join("docker.js"), b"console.log(1);")
            .expect("write docker.js");
        // Directory colliding with executable name must be ignored.
        std::fs::create_dir_all(shim_only_dir.join("podman.exe")).expect("create dir collision");

        // Batch-only wrapper dir + native+batch tie-breaker.
        let kubectl_cmd = batch_only_dir.join("kubectl.cmd");
        std::fs::write(&kubectl_cmd, b"@echo off\r\n").expect("write kubectl.cmd");
        std::fs::write(desktop_dir.join("docker.cmd"), b"@echo off\r\n").expect("write docker.cmd");

        // Rare extensionless PE binary fallback.
        let extensionless_pe = pe_only_dir.join("nerdctl");
        std::fs::write(&extensionless_pe, b"MZ\x90\x00pe-no-ext").expect("write pe");

        let standard_pathext = Some(".COM;.EXE;.BAT;.CMD;.VBS;.JS;.MSC");

        // 1. Bare "docker" resolves to `docker.exe`, skipping both the earlier POSIX shim dir
        //    and the sibling extensionless WSL2 wrapper inside `docker-desktop-bin`.
        let found_docker = resolve_binary_windows(
            "docker",
            &[PathBuf::new(), shim_only_dir.clone(), desktop_dir.clone()],
            standard_pathext,
        );
        assert_eq!(found_docker.as_deref(), Some(desktop_exe.as_path()));

        // 2. Direct path pointing to `...\docker` without `.exe` still resolves to `docker.exe`.
        let direct_without_ext = desktop_posix_shim.to_string_lossy();
        let found_direct = resolve_binary_windows(&direct_without_ext, &[], standard_pathext);
        assert_eq!(found_direct.as_deref(), Some(desktop_exe.as_path()));

        // 3. Directory with ONLY a POSIX shell shim + `.js` returns None (never os error 193).
        assert_eq!(
            resolve_binary_windows(
                "docker",
                std::slice::from_ref(&shim_only_dir),
                standard_pathext
            ),
            None
        );

        // 4. Directory named `podman.exe` is not treated as an executable file.
        assert_eq!(
            resolve_binary_windows(
                "podman",
                std::slice::from_ref(&shim_only_dir),
                standard_pathext
            ),
            None
        );

        // 5. Native `.exe` beats `.cmd` even when custom PATHEXT lists `.CMD` first;
        //    batch-only `.cmd` still resolves when no `.exe`/`.com` exists.
        assert_eq!(
            resolve_binary_windows(
                "docker",
                std::slice::from_ref(&desktop_dir),
                Some(".CMD;.EXE")
            ),
            Some(desktop_exe.clone())
        );
        assert_eq!(
            resolve_binary_windows(
                "kubectl",
                std::slice::from_ref(&batch_only_dir),
                standard_pathext
            ),
            Some(kubectl_cmd)
        );

        // 6. Bare name with explicit `.exe` extension resolves directly.
        assert_eq!(
            resolve_binary_windows("docker.exe", &[desktop_dir], standard_pathext),
            Some(desktop_exe)
        );

        // 7. Extensionless PE binary (`MZ` header) works via Pass 2 fallback.
        assert_eq!(
            resolve_binary_windows("nerdctl", &[pe_only_dir], standard_pathext),
            Some(extensionless_pe)
        );
    }

    #[test]
    fn snapshot_content_eq_and_apply_refresh_suppress_noop_and_preserve_on_transient_remote_error()
    {
        let ctr = ContainerInfo {
            runtime: ContainerRuntime::Docker,
            id: "d65a83cb9752".to_string(),
            short_id: "d65a83cb9752".to_string(),
            name: "brave_ramanujan".to_string(),
            image: "nginx:alpine".to_string(),
            status: "Up 2m".to_string(),
            state: ContainerState::Running,
            ports: vec!["80/tcp".to_string()],
            compose_project: None,
        };

        let mut snap = DiscoverySnapshot::default();
        let initial = DiscoverySnapshot {
            docker_available: true,
            docker_containers: vec![ctr.clone()],
            last_refreshed_epoch_secs: Some(100),
            refreshing: false,
            ..Default::default()
        };
        assert!(!snap.content_eq(&initial));
        assert!(snap.apply_refresh(initial.clone()));
        assert_eq!(snap.docker_containers.len(), 1);
        assert!(!snap.refreshing);

        // Identical content with newer timestamp -> no repaint needed.
        let same_later = DiscoverySnapshot {
            last_refreshed_epoch_secs: Some(115),
            ..initial.clone()
        };
        assert!(snap.content_eq(&same_later));
        assert!(!snap.apply_refresh(same_later));
        assert_eq!(snap.last_refreshed_epoch_secs, Some(115));

        // Transitioning refreshing: true -> false forces repaint even with identical content.
        snap.refreshing = true;
        assert!(snap.apply_refresh(DiscoverySnapshot {
            last_refreshed_epoch_secs: Some(120),
            ..initial.clone()
        }));
        assert!(!snap.refreshing);

        // Transient remote error keeps previously discovered containers intact.
        let transient_err = DiscoverySnapshot {
            last_refreshed_epoch_secs: Some(135),
            remote_error: Some("Failed to open channel".to_string()),
            ..Default::default()
        };
        assert!(snap.apply_refresh(transient_err));
        assert!(snap.docker_available);
        assert_eq!(snap.docker_containers.len(), 1);
        assert_eq!(snap.remote_error.as_deref(), Some("Failed to open channel"));

        // Repeating the same transient error does not churn the UI.
        let same_err = DiscoverySnapshot {
            last_refreshed_epoch_secs: Some(150),
            remote_error: Some("Failed to open channel".to_string()),
            ..Default::default()
        };
        assert!(!snap.apply_refresh(same_err));

        // Recovery clears the warning banner and reports changed.
        assert!(snap.apply_refresh(DiscoverySnapshot {
            last_refreshed_epoch_secs: Some(165),
            ..initial.clone()
        }));
        assert!(snap.remote_error.is_none());

        // Container state change reports changed.
        let mut stopped_ctr = ctr;
        stopped_ctr.state = ContainerState::Exited;
        assert!(snap.apply_refresh(DiscoverySnapshot {
            docker_containers: vec![stopped_ctr],
            last_refreshed_epoch_secs: Some(180),
            ..initial
        }));
        assert_eq!(snap.docker_containers[0].state, ContainerState::Exited);
    }
}
