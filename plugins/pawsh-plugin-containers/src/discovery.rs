//! Async, non-blocking auto-discovery and JSON/CLI output parsers for Docker, Podman, and
//! Kubernetes (`kubectl`).
//!
//! All subprocess probes run with bounded timeouts and gracefully report unavailability when a
//! CLI binary is absent or its daemon/cluster is offline.

use crate::model::{
    ContainerInfo, ContainerRuntime, ContainerState, ContainersPluginConfig, KubeContainerStatus,
    KubeContext, KubePodInfo, KubePodPhase,
};
use serde_json::Value;
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Per-CLI probe timeout so offline daemons or unreachable clusters never stall discovery.
const CLI_PROBE_TIMEOUT: Duration = Duration::from_secs(5);

/// Cached discovery snapshot across Docker, Podman, and Kubernetes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiscoverySnapshot {
    pub docker_available: bool,
    pub docker_error: Option<String>,
    pub docker_containers: Vec<ContainerInfo>,

    pub podman_available: bool,
    pub podman_error: Option<String>,
    pub podman_containers: Vec<ContainerInfo>,

    pub kubectl_available: bool,
    pub kubectl_error: Option<String>,
    pub kube_contexts: Vec<KubeContext>,
    pub current_context: Option<String>,
    pub kube_namespaces: Vec<String>,
    pub kube_pods: Vec<KubePodInfo>,

    pub last_refreshed_epoch_secs: Option<u64>,
    pub refreshing: bool,
}

impl DiscoverySnapshot {
    /// Returns all discovered Docker + Podman containers combined.
    pub fn all_containers(&self) -> impl Iterator<Item = &ContainerInfo> {
        self.docker_containers
            .iter()
            .chain(self.podman_containers.iter())
    }

    /// Total number of discovered containers + pods.
    pub fn total_items(&self) -> usize {
        self.docker_containers.len() + self.podman_containers.len() + self.kube_pods.len()
    }
}

/// Checks whether `binary` resolves to an existing executable file (direct path or via `PATH`).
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
async fn run_cli_capture(program: &str, args: &[&str]) -> Result<String, String> {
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
        .map_err(|_| format!("{program} timed out after {}s", CLI_PROBE_TIMEOUT.as_secs()))?
        .map_err(|err| format!("failed to run {program}: {err}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let first_line = stderr
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim();
        return Err(if first_line.is_empty() {
            format!("{program} exited with status {}", output.status)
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
    if detect_binary_on_path(binary).is_none() {
        return (false, None, Vec::new());
    }

    match run_cli_capture(binary, &["ps", "-a", "--format", "json"]).await {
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
    if detect_binary_on_path(binary).is_none() {
        return KubeDiscoveryOutcome {
            available: false,
            error: None,
            contexts: Vec::new(),
            current_context: None,
            namespaces: Vec::new(),
            pods: Vec::new(),
        };
    }

    // Prefer JSON kubeconfig view; fall back to `get-contexts` if needed.
    let contexts = match run_cli_capture(binary, &["config", "view", "-o", "json"]).await {
        Ok(json_out) => match parse_kubectl_config_json(&json_out) {
            Ok(ctxs) if !ctxs.is_empty() => ctxs,
            _ => match run_cli_capture(binary, &["config", "get-contexts", "--no-headers"]).await {
                Ok(text_out) => parse_kubectl_contexts(&text_out),
                Err(_) => Vec::new(),
            },
        },
        Err(_) => {
            match run_cli_capture(binary, &["config", "get-contexts", "--no-headers"]).await {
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
        && let Ok(valid_ctx) = crate::argv::validate_identifier("context", &active_ctx_name)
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
        && let Ok(valid_ns) = crate::argv::validate_identifier("namespace", ns)
    {
        pod_args.push("-n".to_string());
        pod_args.push(valid_ns);
    }
    pod_args.push("-o".to_string());
    pod_args.push("json".to_string());

    let pod_arg_refs: Vec<&str> = pod_args.iter().map(String::as_str).collect();
    let (pods, error) = match run_cli_capture(binary, &pod_arg_refs).await {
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

/// Runs concurrent async discovery across Docker, Podman, and Kubernetes.
pub async fn discover_all(config: &ContainersPluginConfig) -> DiscoverySnapshot {
    let (
        (docker_available, docker_error, docker_containers),
        (podman_available, podman_error, podman_containers),
        kube,
    ) = tokio::join!(
        discover_runtime(ContainerRuntime::Docker, config.docker_binary.trim()),
        discover_runtime(ContainerRuntime::Podman, config.podman_binary.trim()),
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
        kubectl_available: kube.available,
        kubectl_error: kube.error,
        kube_contexts: kube.contexts,
        current_context: kube.current_context,
        kube_namespaces: kube.namespaces,
        kube_pods: kube.pods,
        last_refreshed_epoch_secs: now_secs,
        refreshing: false,
    }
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
            kubectl_binary: "pawsh-nonexistent-kubectl-bin-9999".to_string(),
            ..ContainersPluginConfig::default()
        };
        let snap = discover_all(&cfg).await;
        assert!(!snap.docker_available);
        assert!(!snap.podman_available);
        assert!(!snap.kubectl_available);
        assert!(snap.docker_error.is_none());
        assert!(snap.podman_error.is_none());
        assert!(snap.kubectl_error.is_none());
        assert_eq!(snap.total_items(), 0);
        assert!(snap.last_refreshed_epoch_secs.is_some());
    }
}
