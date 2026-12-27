//! Structured models, URI parsing, `SessionTarget` codecs, and configuration for
//! `pawsh.containers` (Docker, Podman, and Kubernetes).

use crate::i18n::ContainersKey;
use crate::{SCHEME_DOCKER, SCHEME_K8S, SCHEME_NERDCTL, SCHEME_PODMAN};
use pawsh_core::{SessionId, SessionTarget, TransportError};
use pawsh_ui::IconName;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Lightweight descriptor referencing a live remote SSH session hosting containers or `kubectl`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RemoteSessionRef {
    pub session_id: SessionId,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
}

/// Active container discovery host scope (`Local` machine or a connected remote SSH session).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiscoverySource {
    #[default]
    Local,
    Remote(RemoteSessionRef),
}

impl DiscoverySource {
    #[inline]
    pub const fn is_remote(&self) -> bool {
        matches!(self, Self::Remote(_))
    }

    #[inline]
    pub const fn remote_session_id(&self) -> Option<SessionId> {
        match self {
            Self::Local => None,
            Self::Remote(r) => Some(r.session_id),
        }
    }

    #[inline]
    pub fn remote_label(&self) -> Option<&str> {
        match self {
            Self::Local => None,
            Self::Remote(r) => Some(r.label.as_str()),
        }
    }

    #[inline]
    pub const fn remote_ref(&self) -> Option<&RemoteSessionRef> {
        match self {
            Self::Local => None,
            Self::Remote(r) => Some(r),
        }
    }
}

/// Ephemeral per-remote-session Kubernetes context/namespace selection (kept isolated from
/// persisted local `ContainersPluginConfig`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RemoteKubeSelection {
    pub selected_context: Option<String>,
    pub selected_namespace: Option<String>,
    pub all_namespaces: bool,
}

/// Supported local/OCI container runtimes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRuntime {
    Docker,
    Podman,
    Nerdctl,
}

impl ContainerRuntime {
    /// Transport scheme identifier registered with `PluginHost`.
    #[inline]
    pub const fn scheme(self) -> &'static str {
        match self {
            Self::Docker => SCHEME_DOCKER,
            Self::Podman => SCHEME_PODMAN,
            Self::Nerdctl => SCHEME_NERDCTL,
        }
    }

    /// Default CLI executable name for this runtime.
    #[inline]
    pub const fn default_binary(self) -> &'static str {
        match self {
            Self::Docker => "docker",
            Self::Podman => "podman",
            Self::Nerdctl => "nerdctl",
        }
    }

    /// Human-readable display label.
    #[inline]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Docker => "Docker",
            Self::Podman => "Podman",
            Self::Nerdctl => "nerdctl",
        }
    }
}

impl fmt::Display for ContainerRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}

/// Lifecycle state of a Docker or Podman container.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerState {
    Running,
    Paused,
    Restarting,
    Created,
    Exited,
    Dead,
    #[default]
    Unknown,
}

impl ContainerState {
    /// Normalizes a raw Docker/Podman `State` or `Status` string into a [`ContainerState`].
    pub fn from_raw(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower == "running" || lower.starts_with("up ") || lower == "up" {
            Self::Running
        } else if lower == "paused" || lower.contains("(paused)") {
            Self::Paused
        } else if lower == "restarting" || lower.starts_with("restarting") {
            Self::Restarting
        } else if lower == "created" || lower == "configured" {
            Self::Created
        } else if lower == "exited" || lower.starts_with("exited") || lower == "stopped" {
            Self::Exited
        } else if lower == "dead" || lower == "removing" {
            Self::Dead
        } else {
            Self::Unknown
        }
    }

    #[inline]
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }

    /// Returns the compile-time typed translation key for this state's status badge.
    #[inline]
    pub const fn message_key(self) -> ContainersKey {
        match self {
            Self::Running => ContainersKey::StateRunning,
            Self::Paused => ContainersKey::StatePaused,
            Self::Restarting => ContainersKey::StateRestarting,
            Self::Created => ContainersKey::StateCreated,
            Self::Exited => ContainersKey::StateExited,
            Self::Dead => ContainersKey::StateDead,
            Self::Unknown => ContainersKey::StateUnknown,
        }
    }

    /// Returns the translation key for this state's status badge.
    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Structured metadata for a discovered Docker or Podman container.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContainerInfo {
    pub runtime: ContainerRuntime,
    pub id: String,
    pub short_id: String,
    pub name: String,
    pub image: String,
    pub status: String,
    pub state: ContainerState,
    pub ports: Vec<String>,
    pub compose_project: Option<String>,
}

impl ContainerInfo {
    /// Best human-readable display name (falls back to `short_id` when unnamed).
    pub fn display_name(&self) -> &str {
        if !self.name.trim().is_empty() {
            &self.name
        } else if !self.short_id.trim().is_empty() {
            &self.short_id
        } else {
            &self.id
        }
    }

    /// Builds a [`ContainerTargetSpec`] targeting this container in `mode` on the local machine.
    pub fn to_target_spec(
        &self,
        mode: ContainerSessionMode,
        config: &ContainersPluginConfig,
    ) -> ContainerTargetSpec {
        self.to_target_spec_for_source(mode, config, None)
    }

    /// Builds a [`ContainerTargetSpec`] targeting this container in `mode`, optionally bound to a
    /// live remote SSH session `remote`.
    pub fn to_target_spec_for_source(
        &self,
        mode: ContainerSessionMode,
        config: &ContainersPluginConfig,
        remote: Option<&RemoteSessionRef>,
    ) -> ContainerTargetSpec {
        let target_id = if self.id.trim().is_empty() {
            self.name.clone()
        } else {
            self.id.clone()
        };
        ContainerTargetSpec::Container {
            runtime: self.runtime,
            container_id: target_id,
            container_name: self.display_name().to_string(),
            mode,
            shell: Some(config.default_shell.clone()),
            fallback_shell: Some(config.fallback_shell.clone()),
            user: None,
            tail_lines: config.default_log_tail,
            follow: true,
            timestamps: config.log_timestamps,
            remote_session_id: remote.map(|r| r.session_id),
            remote_label: remote.map(|r| r.label.clone()),
        }
    }
}

/// Structured Kubernetes kubeconfig context entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KubeContext {
    pub name: String,
    pub cluster: String,
    pub auth_info: String,
    pub namespace: Option<String>,
    pub is_current: bool,
}

impl KubeContext {
    /// Returns the effective default namespace for this context (`"default"` if unspecified).
    pub fn effective_namespace(&self) -> &str {
        self.namespace
            .as_deref()
            .map(str::trim)
            .filter(|ns| !ns.is_empty())
            .unwrap_or("default")
    }
}

/// Lifecycle phase of a Kubernetes pod.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KubePodPhase {
    Running,
    Pending,
    Succeeded,
    Failed,
    #[default]
    Unknown,
}

impl KubePodPhase {
    pub fn from_raw(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" => Self::Running,
            "pending" => Self::Pending,
            "succeeded" | "completed" => Self::Succeeded,
            "failed" | "error" | "crashloopbackoff" => Self::Failed,
            _ => Self::Unknown,
        }
    }

    #[inline]
    pub const fn is_running(self) -> bool {
        matches!(self, Self::Running)
    }

    /// Returns the compile-time typed translation key for this pod phase badge.
    #[inline]
    pub const fn message_key(self) -> ContainersKey {
        match self {
            Self::Running => ContainersKey::StateRunning,
            Self::Pending => ContainersKey::StatePending,
            Self::Succeeded => ContainersKey::StateSucceeded,
            Self::Failed => ContainersKey::StateFailed,
            Self::Unknown => ContainersKey::StateUnknown,
        }
    }

    #[inline]
    pub const fn i18n_key(self) -> &'static str {
        self.message_key().key()
    }
}

/// Per-container readiness & state inside a Kubernetes pod.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KubeContainerStatus {
    pub name: String,
    pub ready: bool,
    pub state: String,
}

/// Structured metadata for a discovered Kubernetes pod.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KubePodInfo {
    pub context: String,
    pub namespace: String,
    pub pod: String,
    pub containers: Vec<String>,
    pub container_statuses: Vec<KubeContainerStatus>,
    pub phase: KubePodPhase,
    pub ready: String,
    pub node: Option<String>,
}

impl KubePodInfo {
    /// Builds a [`ContainerTargetSpec`] targeting `container` (or the pod's default container) on
    /// the local machine.
    pub fn to_target_spec(
        &self,
        container: Option<String>,
        mode: ContainerSessionMode,
        config: &ContainersPluginConfig,
    ) -> ContainerTargetSpec {
        self.to_target_spec_for_source(container, mode, config, None)
    }

    /// Builds a [`ContainerTargetSpec`] targeting `container` (or the pod's default container),
    /// optionally bound to a live remote SSH session `remote`.
    pub fn to_target_spec_for_source(
        &self,
        container: Option<String>,
        mode: ContainerSessionMode,
        config: &ContainersPluginConfig,
        remote: Option<&RemoteSessionRef>,
    ) -> ContainerTargetSpec {
        let resolved_container = container.or_else(|| {
            if self.containers.len() == 1 {
                self.containers.first().cloned()
            } else {
                None
            }
        });
        ContainerTargetSpec::Kubernetes {
            context: (!self.context.trim().is_empty()).then(|| self.context.clone()),
            namespace: if self.namespace.trim().is_empty() {
                "default".to_string()
            } else {
                self.namespace.clone()
            },
            pod: self.pod.clone(),
            container: resolved_container,
            mode,
            shell: Some(config.default_shell.clone()),
            fallback_shell: Some(config.fallback_shell.clone()),
            tail_lines: config.default_log_tail,
            follow: true,
            timestamps: config.log_timestamps,
            remote_session_id: remote.map(|r| r.session_id),
            remote_label: remote.map(|r| r.label.clone()),
        }
    }
}

/// Session operation mode launched over the container PTY transport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainerSessionMode {
    /// Interactive PTY shell (`exec -it`).
    #[default]
    Exec,
    /// Streaming log tail (`logs -f --tail <N>`).
    Logs,
}

impl ContainerSessionMode {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Exec => "exec",
            Self::Logs => "logs",
        }
    }
}

/// Default number of historical lines requested for container/pod `logs` streams.
pub const DEFAULT_LOG_TAIL_LINES: u32 = 200;

/// Serialized session target specification stored inside [`SessionTarget::payload`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContainerTargetSpec {
    Container {
        runtime: ContainerRuntime,
        container_id: String,
        #[serde(default)]
        container_name: String,
        #[serde(default)]
        mode: ContainerSessionMode,
        #[serde(default)]
        shell: Option<String>,
        #[serde(default)]
        fallback_shell: Option<String>,
        #[serde(default)]
        user: Option<String>,
        #[serde(default = "default_tail_lines")]
        tail_lines: u32,
        #[serde(default = "default_true")]
        follow: bool,
        #[serde(default)]
        timestamps: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_session_id: Option<SessionId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_label: Option<String>,
    },
    Kubernetes {
        #[serde(default)]
        context: Option<String>,
        namespace: String,
        pod: String,
        #[serde(default)]
        container: Option<String>,
        #[serde(default)]
        mode: ContainerSessionMode,
        #[serde(default)]
        shell: Option<String>,
        #[serde(default)]
        fallback_shell: Option<String>,
        #[serde(default = "default_tail_lines")]
        tail_lines: u32,
        #[serde(default = "default_true")]
        follow: bool,
        #[serde(default)]
        timestamps: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_session_id: Option<SessionId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        remote_label: Option<String>,
    },
}

const fn default_tail_lines() -> u32 {
    DEFAULT_LOG_TAIL_LINES
}

const fn default_true() -> bool {
    true
}

impl ContainerTargetSpec {
    /// Returns the transport scheme handled by this target (`"docker"`, `"podman"`, or `"k8s"`).
    #[inline]
    pub const fn scheme(&self) -> &'static str {
        match self {
            Self::Container { runtime, .. } => runtime.scheme(),
            Self::Kubernetes { .. } => SCHEME_K8S,
        }
    }

    #[inline]
    pub const fn mode(&self) -> ContainerSessionMode {
        match self {
            Self::Container { mode, .. } | Self::Kubernetes { mode, .. } => *mode,
        }
    }

    #[inline]
    pub const fn remote_session_id(&self) -> Option<SessionId> {
        match self {
            Self::Container {
                remote_session_id, ..
            }
            | Self::Kubernetes {
                remote_session_id, ..
            } => *remote_session_id,
        }
    }

    #[inline]
    pub fn remote_label(&self) -> Option<&str> {
        match self {
            Self::Container { remote_label, .. } | Self::Kubernetes { remote_label, .. } => {
                remote_label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            }
        }
    }

    /// Returns `true` when `self` and `other` refer to the same container/pod endpoint,
    /// runtime, session mode (`Exec` vs `Logs`), and remote host session.
    ///
    /// Ignores ephemeral launch options such as `shell`, `fallback_shell`, `user`, `tail_lines`,
    /// `follow`, `timestamps`, and `remote_label`.
    pub fn matches_session(&self, other: &Self) -> bool {
        fn normalize_opt(opt: Option<&str>) -> Option<&str> {
            opt.map(str::trim).filter(|s| !s.is_empty())
        }

        fn ids_match(a: &str, b: &str) -> bool {
            !a.is_empty()
                && !b.is_empty()
                && (a == b
                    || (a.len() >= 12 && b.starts_with(a))
                    || (b.len() >= 12 && a.starts_with(b)))
        }

        match (self, other) {
            (
                Self::Container {
                    runtime: rt_a,
                    container_id: id_a,
                    container_name: name_a,
                    mode: mode_a,
                    remote_session_id: rem_a,
                    ..
                },
                Self::Container {
                    runtime: rt_b,
                    container_id: id_b,
                    container_name: name_b,
                    mode: mode_b,
                    remote_session_id: rem_b,
                    ..
                },
            ) => {
                if rt_a != rt_b || mode_a != mode_b || rem_a != rem_b {
                    return false;
                }
                let id_a = id_a.trim();
                let id_b = id_b.trim();
                let name_a = name_a.trim().trim_start_matches('/');
                let name_b = name_b.trim().trim_start_matches('/');

                let a_has_distinct_id = !id_a.is_empty() && id_a != name_a;
                let b_has_distinct_id = !id_b.is_empty() && id_b != name_b;
                if a_has_distinct_id && b_has_distinct_id {
                    ids_match(id_a, id_b)
                } else {
                    ids_match(id_a, id_b)
                        || (!name_a.is_empty() && name_a == name_b)
                        || (!id_a.is_empty() && id_a == name_b)
                        || (!name_a.is_empty() && name_a == id_b)
                }
            }
            (
                Self::Kubernetes {
                    context: ctx_a,
                    namespace: ns_a,
                    pod: pod_a,
                    container: c_a,
                    mode: mode_a,
                    remote_session_id: rem_a,
                    ..
                },
                Self::Kubernetes {
                    context: ctx_b,
                    namespace: ns_b,
                    pod: pod_b,
                    container: c_b,
                    mode: mode_b,
                    remote_session_id: rem_b,
                    ..
                },
            ) => {
                if mode_a != mode_b || rem_a != rem_b {
                    return false;
                }
                let pod_a = pod_a.trim();
                let pod_b = pod_b.trim();
                if pod_a.is_empty() || pod_a != pod_b {
                    return false;
                }
                let ns_a = normalize_opt(Some(ns_a.as_str())).unwrap_or("default");
                let ns_b = normalize_opt(Some(ns_b.as_str())).unwrap_or("default");
                normalize_opt(ctx_a.as_deref()) == normalize_opt(ctx_b.as_deref())
                    && ns_a == ns_b
                    && normalize_opt(c_a.as_deref()) == normalize_opt(c_b.as_deref())
            }
            _ => false,
        }
    }

    /// Formats a concise tab/title label for this container session.
    pub fn display_label(&self) -> String {
        let base = match self {
            Self::Container {
                container_id,
                container_name,
                mode,
                ..
            } => {
                let name = if container_name.trim().is_empty() {
                    container_id.as_str()
                } else {
                    container_name.as_str()
                };
                match mode {
                    ContainerSessionMode::Exec => name.to_string(),
                    ContainerSessionMode::Logs => format!("{name} (logs)"),
                }
            }
            Self::Kubernetes {
                pod,
                container,
                mode,
                ..
            } => {
                let name = match container.as_deref().filter(|c| !c.trim().is_empty()) {
                    Some(c) => format!("{pod}/{c}"),
                    None => pod.clone(),
                };
                match mode {
                    ContainerSessionMode::Exec => name,
                    ContainerSessionMode::Logs => format!("{name} (logs)"),
                }
            }
        };
        match self.remote_label() {
            Some(host) => format!("{base} @ {host}"),
            None => base,
        }
    }

    /// Formats a secondary subtitle showing runtime / host / namespace / context.
    pub fn display_subtitle(&self) -> String {
        let host = self.remote_label();
        match self {
            Self::Container {
                runtime,
                container_id,
                mode,
                ..
            } => {
                let short: String = container_id.chars().take(12).collect();
                match host {
                    Some(h) => format!(
                        "{} {} · {h} · {short}",
                        runtime.display_name(),
                        mode.as_str()
                    ),
                    None => format!("{} {} · {short}", runtime.display_name(), mode.as_str()),
                }
            }
            Self::Kubernetes {
                context,
                namespace,
                mode,
                ..
            } => {
                let loc = match context.as_deref().filter(|c| !c.trim().is_empty()) {
                    Some(ctx) => format!("{ctx}/{namespace}"),
                    None => namespace.clone(),
                };
                match host {
                    Some(h) => format!("k8s {} · {h} · {loc}", mode.as_str()),
                    None => format!("k8s {} · {loc}", mode.as_str()),
                }
            }
        }
    }

    /// Converts this target spec into a Core [`SessionTarget`].
    pub fn to_session_target(&self) -> SessionTarget {
        let mut target = SessionTarget::custom(self.scheme(), self.display_label(), self)
            .unwrap_or_else(|_| SessionTarget {
                transport_id: self.scheme().to_string(),
                label: self.display_label(),
                subtitle: None,
                icon_path: None,
                color_tag: None,
                env_tag: None,
                payload: serde_json::Value::Null,
            });
        target.subtitle = Some(self.display_subtitle());
        target.icon_path = Some(IconName::Container.asset_path().to_string());
        target
    }

    /// Decodes a [`ContainerTargetSpec`] from a [`SessionTarget`], supporting both structured
    /// JSON payloads and URI fallback payloads (`"docker://..."` or `{"uri": "k8s://..."}`).
    pub fn from_session_target(target: &SessionTarget) -> Result<Self, TransportError> {
        if let Ok(spec) = target.decode_payload::<Self>() {
            return Ok(spec);
        }

        if let Some(uri) = target.payload.as_str() {
            return parse_container_uri(uri).map_err(TransportError::ConnectionFailed);
        }

        if let Some(uri) = target
            .payload
            .get("uri")
            .and_then(serde_json::Value::as_str)
        {
            return parse_container_uri(uri).map_err(TransportError::ConnectionFailed);
        }

        // Fall back to constructing a URI from `transport_id` + `label` if payload is empty.
        let fallback_uri = format!("{}://{}", target.transport_id, target.label.trim());
        parse_container_uri(&fallback_uri).map_err(TransportError::ConnectionFailed)
    }
}

/// Parses a container transport URI into a [`ContainerTargetSpec`].
///
/// Supported forms:
/// - `docker://[user@]<container>[/exec|/logs][?shell=/bin/bash&fallback=/bin/sh&tail=200&follow=true&timestamps=false]`
/// - `podman://[user@]<container>[/exec|/logs][?...]`
/// - `k8s://[context@]<namespace>/<pod>[/<container>][?mode=exec|logs&shell=/bin/sh&tail=200]`
/// - `k8s://[context@]<pod>[?mode=exec|logs]` (defaults namespace to `"default"`)
pub fn parse_container_uri(raw: &str) -> Result<ContainerTargetSpec, String> {
    let trimmed = raw.trim();
    let (scheme_raw, rest) = trimmed.split_once("://").ok_or_else(|| {
        "container URI must include a scheme (docker://, podman://, or k8s://)".to_string()
    })?;
    let scheme = scheme_raw.trim().to_ascii_lowercase();

    let (path_part, query_part) = match rest.split_once('?') {
        Some((p, q)) => (p.trim(), Some(q)),
        None => (rest.trim(), None),
    };
    if path_part.is_empty() {
        return Err(format!("missing target after {scheme}://"));
    }

    let mut mode_override: Option<ContainerSessionMode> = None;
    let mut shell: Option<String> = None;
    let mut fallback_shell: Option<String> = None;
    let mut user_query: Option<String> = None;
    let mut container_query: Option<String> = None;
    let mut tail_lines = DEFAULT_LOG_TAIL_LINES;
    let mut follow = true;
    let mut timestamps = false;

    if let Some(query) = query_part {
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (k.trim().to_ascii_lowercase(), percent_decode(v.trim())),
                None => (pair.trim().to_ascii_lowercase(), String::new()),
            };
            match k.as_str() {
                "mode" => {
                    mode_override = match v.to_ascii_lowercase().as_str() {
                        "exec" | "shell" => Some(ContainerSessionMode::Exec),
                        "logs" | "log" => Some(ContainerSessionMode::Logs),
                        other => {
                            return Err(format!("invalid mode '{other}' (expected exec or logs)"));
                        }
                    };
                }
                "shell" if !v.is_empty() => shell = Some(v),
                "fallback" | "fallback_shell" if !v.is_empty() => fallback_shell = Some(v),
                "user" | "u" if !v.is_empty() => user_query = Some(v),
                "container" | "c" if !v.is_empty() => container_query = Some(v),
                "tail" if !v.is_empty() => {
                    tail_lines = v
                        .parse::<u32>()
                        .map_err(|_| format!("invalid tail line count '{v}'"))?
                        .clamp(1, 50_000);
                }
                "follow" => {
                    follow = !matches!(v.to_ascii_lowercase().as_str(), "0" | "false" | "no");
                }
                "timestamps" | "ts" => {
                    timestamps =
                        matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "");
                }
                _ => {}
            }
        }
    }

    match scheme.as_str() {
        SCHEME_DOCKER | SCHEME_PODMAN | SCHEME_NERDCTL => {
            let runtime = match scheme.as_str() {
                SCHEME_DOCKER => ContainerRuntime::Docker,
                SCHEME_PODMAN => ContainerRuntime::Podman,
                _ => ContainerRuntime::Nerdctl,
            };
            let (user_prefix, after_user) = match path_part.split_once('@') {
                Some((u, r)) if !u.trim().is_empty() => (Some(percent_decode(u.trim())), r),
                Some((_, _)) => return Err("empty user before '@' in container URI".to_string()),
                None => (None, path_part),
            };
            let segments: Vec<&str> = after_user.split('/').filter(|s| !s.is_empty()).collect();
            if segments.is_empty() {
                return Err(format!("missing container name/ID in {scheme}:// URI"));
            }
            let container_name = percent_decode(segments[0]);
            let path_mode = match segments.get(1).map(|s| s.to_ascii_lowercase()).as_deref() {
                Some("logs" | "log") => Some(ContainerSessionMode::Logs),
                Some("exec" | "shell") => Some(ContainerSessionMode::Exec),
                Some(other) => {
                    return Err(format!(
                        "unknown container action '/{other}' (expected /exec or /logs)"
                    ));
                }
                None => None,
            };
            let mode = mode_override
                .or(path_mode)
                .unwrap_or(ContainerSessionMode::Exec);
            Ok(ContainerTargetSpec::Container {
                runtime,
                container_id: container_name.clone(),
                container_name,
                mode,
                shell,
                fallback_shell,
                user: user_query.or(user_prefix),
                tail_lines,
                follow,
                timestamps,
                remote_session_id: None,
                remote_label: None,
            })
        }
        SCHEME_K8S | "kubernetes" | "kube" => {
            let (context, after_ctx) = match path_part.split_once('@') {
                Some((ctx, r)) if !ctx.trim().is_empty() => (Some(percent_decode(ctx.trim())), r),
                Some((_, _)) => return Err("empty kube context before '@'".to_string()),
                None => (None, path_part),
            };
            let segments: Vec<&str> = after_ctx.split('/').filter(|s| !s.is_empty()).collect();
            let (namespace, pod, container_path) = match segments.as_slice() {
                [] => return Err("missing Kubernetes pod name in k8s:// URI".to_string()),
                [pod] => ("default".to_string(), percent_decode(pod), None),
                [ns, pod] => (percent_decode(ns), percent_decode(pod), None),
                [ns, pod, container, ..] => (
                    percent_decode(ns),
                    percent_decode(pod),
                    Some(percent_decode(container)),
                ),
            };
            let mode = mode_override.unwrap_or(ContainerSessionMode::Exec);
            Ok(ContainerTargetSpec::Kubernetes {
                context,
                namespace,
                pod,
                container: container_query.or(container_path),
                mode,
                shell,
                fallback_shell,
                tail_lines,
                follow,
                timestamps,
                remote_session_id: None,
                remote_label: None,
            })
        }
        _ => Err(format!("unsupported container URI scheme '{scheme}'")),
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Persisted TOML settings under `[plugins.settings."pawsh.containers"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ContainersPluginConfig {
    pub sidebar_open: bool,
    pub sidebar_width: f32,
    pub docker_binary: String,
    pub podman_binary: String,
    pub nerdctl_binary: String,
    pub kubectl_binary: String,
    pub default_shell: String,
    pub fallback_shell: String,
    pub default_log_tail: u32,
    pub log_timestamps: bool,
    /// Background auto-refresh interval in seconds (`0` disables periodic polling).
    pub auto_refresh_secs: u64,
    pub show_stopped_containers: bool,
    pub selected_kube_context: Option<String>,
    pub selected_kube_namespace: Option<String>,
    pub all_namespaces: bool,
    /// Enable container & Kubernetes discovery over connected remote SSH sessions.
    #[serde(default = "default_true")]
    pub remote_discovery_enabled: bool,
    /// Automatically follow the currently focused remote SSH session when not manually pinned.
    #[serde(default = "default_true")]
    pub follow_active_remote: bool,
}

impl Default for ContainersPluginConfig {
    fn default() -> Self {
        Self {
            sidebar_open: false,
            sidebar_width: 280.0,
            docker_binary: "docker".to_string(),
            podman_binary: "podman".to_string(),
            nerdctl_binary: "nerdctl".to_string(),
            kubectl_binary: "kubectl".to_string(),
            default_shell: "/bin/bash".to_string(),
            fallback_shell: "/bin/sh".to_string(),
            default_log_tail: DEFAULT_LOG_TAIL_LINES,
            log_timestamps: false,
            auto_refresh_secs: 15,
            show_stopped_containers: true,
            selected_kube_context: None,
            selected_kube_namespace: None,
            all_namespaces: false,
            remote_discovery_enabled: true,
            follow_active_remote: true,
        }
    }
}

impl ContainersPluginConfig {
    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let mut cfg = value
            .cloned()
            .and_then(|v| v.try_into::<Self>().ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg
    }

    pub fn normalize(&mut self) {
        self.sidebar_width = self.sidebar_width.clamp(220.0, 420.0);
        if self.docker_binary.trim().is_empty() {
            self.docker_binary = "docker".to_string();
        }
        if self.podman_binary.trim().is_empty() {
            self.podman_binary = "podman".to_string();
        }
        if self.nerdctl_binary.trim().is_empty() {
            self.nerdctl_binary = "nerdctl".to_string();
        }
        if self.kubectl_binary.trim().is_empty() {
            self.kubectl_binary = "kubectl".to_string();
        }
        if self.default_shell.trim().is_empty() {
            self.default_shell = "/bin/bash".to_string();
        }
        if self.fallback_shell.trim().is_empty() {
            self.fallback_shell = "/bin/sh".to_string();
        }
        self.default_log_tail = self.default_log_tail.clamp(10, 50_000);
        if self.auto_refresh_secs > 3600 {
            self.auto_refresh_secs = 3600;
        }
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Returns the configured binary executable for `runtime`.
    pub fn binary_for_runtime(&self, runtime: ContainerRuntime) -> &str {
        match runtime {
            ContainerRuntime::Docker => self.docker_binary.trim(),
            ContainerRuntime::Podman => self.podman_binary.trim(),
            ContainerRuntime::Nerdctl => self.nerdctl_binary.trim(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_docker_podman_and_k8s_uris_and_roundtrips_session_target() {
        let docker = parse_container_uri("docker://root@web-app/exec?shell=%2Fbin%2Fzsh").unwrap();
        assert_eq!(docker.scheme(), "docker");
        assert_eq!(docker.mode(), ContainerSessionMode::Exec);
        assert_eq!(docker.display_label(), "web-app");
        let st = docker.to_session_target();
        assert_eq!(st.transport_id, "docker");
        assert_eq!(
            ContainerTargetSpec::from_session_target(&st).unwrap(),
            docker
        );

        let podman =
            parse_container_uri("podman://db-1/logs?tail=500&timestamps=true&follow=false")
                .unwrap();
        assert_eq!(podman.scheme(), "podman");
        assert_eq!(podman.mode(), ContainerSessionMode::Logs);
        assert_eq!(podman.display_label(), "db-1 (logs)");
        match &podman {
            ContainerTargetSpec::Container {
                tail_lines,
                timestamps,
                follow,
                ..
            } => {
                assert_eq!(*tail_lines, 500);
                assert!(*timestamps);
                assert!(!*follow);
            }
            ContainerTargetSpec::Kubernetes { .. } => panic!("expected Container variant"),
        }

        let k8s =
            parse_container_uri("k8s://prod-eks@payments/api-7d9f/app?mode=logs&tail=100").unwrap();
        assert_eq!(k8s.scheme(), "k8s");
        assert_eq!(k8s.display_label(), "api-7d9f/app (logs)");
        match &k8s {
            ContainerTargetSpec::Kubernetes {
                context,
                namespace,
                pod,
                container,
                mode,
                tail_lines,
                ..
            } => {
                assert_eq!(context.as_deref(), Some("prod-eks"));
                assert_eq!(namespace, "payments");
                assert_eq!(pod, "api-7d9f");
                assert_eq!(container.as_deref(), Some("app"));
                assert_eq!(*mode, ContainerSessionMode::Logs);
                assert_eq!(*tail_lines, 100);
            }
            ContainerTargetSpec::Container { .. } => panic!("expected Kubernetes variant"),
        }

        let k8s_short = parse_container_uri("k8s://redis-0").unwrap();
        match k8s_short {
            ContainerTargetSpec::Kubernetes { namespace, pod, .. } => {
                assert_eq!(namespace, "default");
                assert_eq!(pod, "redis-0");
            }
            ContainerTargetSpec::Container { .. } => panic!("expected Kubernetes variant"),
        }
    }

    #[test]
    fn rejects_invalid_container_uris() {
        parse_container_uri("not-a-uri").unwrap_err();
        parse_container_uri("docker://").unwrap_err();
        parse_container_uri("docker://@web").unwrap_err();
        parse_container_uri("docker://web/invalid").unwrap_err();
        parse_container_uri("k8s://prod/pod?mode=bogus").unwrap_err();
        parse_container_uri("ssh://host").unwrap_err();
    }

    #[test]
    fn remote_target_roundtrips_and_formats_labels_and_legacy_config_defaults() {
        let cfg = ContainersPluginConfig::default();
        let remote_sid = SessionId::new();
        let remote = RemoteSessionRef {
            session_id: remote_sid,
            label: "prod-1".to_string(),
            subtitle: Some("ops@10.0.0.5".to_string()),
        };

        let info = ContainerInfo {
            runtime: ContainerRuntime::Docker,
            id: "a1b2c3d4e5f67890".to_string(),
            short_id: "a1b2c3d4e5f6".to_string(),
            name: "web-app".to_string(),
            image: "nginx:alpine".to_string(),
            status: "Up 1h".to_string(),
            state: ContainerState::Running,
            ports: Vec::new(),
            compose_project: None,
        };
        let exec_spec =
            info.to_target_spec_for_source(ContainerSessionMode::Exec, &cfg, Some(&remote));
        assert_eq!(exec_spec.remote_session_id(), Some(remote_sid));
        assert_eq!(exec_spec.remote_label(), Some("prod-1"));
        assert_eq!(exec_spec.display_label(), "web-app @ prod-1");
        assert_eq!(
            exec_spec.display_subtitle(),
            "Docker exec · prod-1 · a1b2c3d4e5f6"
        );

        let logs_spec =
            info.to_target_spec_for_source(ContainerSessionMode::Logs, &cfg, Some(&remote));
        assert_eq!(logs_spec.display_label(), "web-app (logs) @ prod-1");

        let st = exec_spec.to_session_target();
        assert_eq!(
            ContainerTargetSpec::from_session_target(&st).unwrap(),
            exec_spec
        );

        let pod = KubePodInfo {
            context: "prod-eks".to_string(),
            namespace: "payments".to_string(),
            pod: "api-0".to_string(),
            containers: vec!["app".to_string()],
            container_statuses: Vec::new(),
            phase: KubePodPhase::Running,
            ready: "1/1".to_string(),
            node: None,
        };
        let pod_spec =
            pod.to_target_spec_for_source(None, ContainerSessionMode::Exec, &cfg, Some(&remote));
        assert_eq!(pod_spec.remote_session_id(), Some(remote_sid));
        assert_eq!(pod_spec.display_label(), "api-0/app @ prod-1");
        assert_eq!(
            pod_spec.display_subtitle(),
            "k8s exec · prod-1 · prod-eks/payments"
        );

        // Legacy TOML missing the new fields defaults both to `true`.
        let legacy_val: toml::Value = toml::from_str("sidebar_open = true\n").unwrap();
        let legacy_cfg = ContainersPluginConfig::from_toml(Some(&legacy_val));
        assert!(legacy_cfg.remote_discovery_enabled);
        assert!(legacy_cfg.follow_active_remote);
    }

    #[test]
    fn matches_session_compares_endpoint_mode_host_and_ids() {
        let remote_a = SessionId::new();
        let remote_b = SessionId::new();
        let full_id = "d65a83cb97520123456789abcdef0123456789abcdef0123456789abcdef0123";
        let short_id = "d65a83cb9752";

        let make_ctr = |runtime,
                        id: &str,
                        name: &str,
                        mode,
                        remote_session_id,
                        remote_label: Option<&str>,
                        shell: Option<&str>,
                        tail_lines| ContainerTargetSpec::Container {
            runtime,
            container_id: id.to_string(),
            container_name: name.to_string(),
            mode,
            shell: shell.map(ToString::to_string),
            fallback_shell: None,
            user: None,
            tail_lines,
            follow: true,
            timestamps: false,
            remote_session_id,
            remote_label: remote_label.map(ToString::to_string),
        };

        let exec_full = make_ctr(
            ContainerRuntime::Docker,
            full_id,
            "brave_ramanujan",
            ContainerSessionMode::Exec,
            Some(remote_a),
            Some("vps-a"),
            Some("/bin/bash"),
            200,
        );
        let exec_short_diff_opts = make_ctr(
            ContainerRuntime::Docker,
            short_id,
            "/brave_ramanujan",
            ContainerSessionMode::Exec,
            Some(remote_a),
            Some("renamed-vps"),
            Some("/bin/sh"),
            500,
        );
        let logs_full = make_ctr(
            ContainerRuntime::Docker,
            full_id,
            "brave_ramanujan",
            ContainerSessionMode::Logs,
            Some(remote_a),
            Some("vps-a"),
            Some("/bin/bash"),
            200,
        );
        let exec_local = make_ctr(
            ContainerRuntime::Docker,
            full_id,
            "brave_ramanujan",
            ContainerSessionMode::Exec,
            None,
            None,
            Some("/bin/bash"),
            200,
        );
        let exec_remote_b = make_ctr(
            ContainerRuntime::Docker,
            full_id,
            "brave_ramanujan",
            ContainerSessionMode::Exec,
            Some(remote_b),
            Some("vps-b"),
            Some("/bin/bash"),
            200,
        );
        let uri_name_only = make_ctr(
            ContainerRuntime::Docker,
            "brave_ramanujan",
            "brave_ramanujan",
            ContainerSessionMode::Exec,
            Some(remote_a),
            None,
            None,
            200,
        );
        let recreated_distinct_id = make_ctr(
            ContainerRuntime::Docker,
            "9999888877776666555544443333222211110000aaaabbbbccccddddeeeeffff",
            "brave_ramanujan",
            ContainerSessionMode::Exec,
            Some(remote_a),
            Some("vps-a"),
            Some("/bin/bash"),
            200,
        );

        assert!(exec_full.matches_session(&exec_short_diff_opts));
        assert!(exec_short_diff_opts.matches_session(&exec_full));
        assert!(exec_full.matches_session(&uri_name_only));
        assert!(uri_name_only.matches_session(&exec_full));
        assert!(!exec_full.matches_session(&logs_full));
        assert!(!exec_full.matches_session(&exec_local));
        assert!(!exec_full.matches_session(&exec_remote_b));
        assert!(!exec_full.matches_session(&recreated_distinct_id));
        assert!(!exec_full.matches_session(&make_ctr(
            ContainerRuntime::Podman,
            full_id,
            "brave_ramanujan",
            ContainerSessionMode::Exec,
            Some(remote_a),
            Some("vps-a"),
            Some("/bin/bash"),
            200,
        )));

        let k8s_a = ContainerTargetSpec::Kubernetes {
            context: Some(" prod ".to_string()),
            namespace: " ".to_string(),
            pod: "api-0".to_string(),
            container: Some("app".to_string()),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/bash".to_string()),
            fallback_shell: None,
            tail_lines: 100,
            follow: true,
            timestamps: false,
            remote_session_id: None,
            remote_label: None,
        };
        let k8s_b = ContainerTargetSpec::Kubernetes {
            context: Some("prod".to_string()),
            namespace: "default".to_string(),
            pod: "api-0".to_string(),
            container: Some("app".to_string()),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            tail_lines: 500,
            follow: false,
            timestamps: true,
            remote_session_id: None,
            remote_label: None,
        };
        let k8s_sidecar = ContainerTargetSpec::Kubernetes {
            context: Some("prod".to_string()),
            namespace: "default".to_string(),
            pod: "api-0".to_string(),
            container: Some("sidecar".to_string()),
            mode: ContainerSessionMode::Exec,
            shell: Some("/bin/sh".to_string()),
            fallback_shell: None,
            tail_lines: 500,
            follow: false,
            timestamps: true,
            remote_session_id: None,
            remote_label: None,
        };
        assert!(k8s_a.matches_session(&k8s_b));
        assert!(!k8s_a.matches_session(&k8s_sidecar));
        assert!(!k8s_a.matches_session(&exec_local));
    }
}
