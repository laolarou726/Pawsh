//! Zero-coupling [`QuickConnectProvider`] contributing discovered Docker/Podman containers,
//! Kubernetes pods, and direct `docker://` / `podman://` / `k8s://` targets to the Command Palette.

use crate::discovery::DiscoverySnapshot;
use crate::i18n::ContainersKey;
use crate::model::{
    ContainerInfo, ContainerSessionMode, KubePodInfo, RemoteSessionRef, parse_container_uri,
};
use crate::plugin::ContainersSharedState;
use crate::{
    CMD_REFRESH, CMD_TOGGLE_SIDEBAR, SCHEME_DOCKER, SCHEME_K8S, SCHEME_NERDCTL, SCHEME_PODMAN,
};
use parking_lot::RwLock;
use pawsh_plugin_api::{
    CommandId, ConnectionCreateAction, ConnectionProviderMeta, QuickConnectEntry,
    QuickConnectProvider,
};
use pawsh_ui::IconName;
use std::sync::Arc;

/// [`QuickConnectProvider`] exposing running containers, Kubernetes pods, and direct URI parsing.
pub struct ContainersQuickConnectProvider {
    shared: Arc<RwLock<ContainersSharedState>>,
}

impl ContainersQuickConnectProvider {
    pub fn new(shared: Arc<RwLock<ContainersSharedState>>) -> Self {
        Self { shared }
    }
}

impl QuickConnectProvider for ContainersQuickConnectProvider {
    fn provider_id(&self) -> &'static str {
        "containers"
    }

    fn provider_meta(&self) -> ConnectionProviderMeta {
        ConnectionProviderMeta {
            provider_id: "containers".to_string(),
            display_name: ContainersKey::SidebarTitle.key().to_string(),
            short_name: ContainersKey::SidebarTitle.key().to_string(),
            icon_path: Some(IconName::Container.asset_path().to_string()),
            transport_schemes: vec![
                SCHEME_DOCKER.to_string(),
                SCHEME_PODMAN.to_string(),
                SCHEME_NERDCTL.to_string(),
                SCHEME_K8S.to_string(),
            ],
            primary_create_command: Some(CommandId::new(CMD_TOGGLE_SIDEBAR)),
            refresh_command: Some(CommandId::new(CMD_REFRESH)),
            priority: 50,
            show_when_empty_in_filter: true,
        }
    }

    fn create_actions(&self) -> Vec<ConnectionCreateAction> {
        vec![ConnectionCreateAction {
            id: CMD_TOGGLE_SIDEBAR.to_string(),
            label: ContainersKey::MenuOpenContainers.key().to_string(),
            description: Some(ContainersKey::MenuOpenContainersDesc.key().to_string()),
            icon_path: Some(IconName::Container.asset_path().to_string()),
            command_id: CommandId::new(CMD_TOGGLE_SIDEBAR),
            shortcut_hint: Some(
                if cfg!(target_os = "macos") {
                    "⌘⌥D"
                } else {
                    "Ctrl+Alt+D"
                }
                .to_string(),
            ),
            priority: 50,
        }]
    }

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.starts_with('>') {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if !(lower.starts_with("docker://")
            || lower.starts_with("podman://")
            || lower.starts_with("nerdctl://")
            || lower.starts_with("k8s://")
            || lower.starts_with("kubernetes://"))
        {
            return None;
        }

        let spec = parse_container_uri(trimmed).ok()?;
        let badge = match spec.mode() {
            ContainerSessionMode::Exec => format!("{} Exec", spec.scheme()),
            ContainerSessionMode::Logs => format!("{} Logs", spec.scheme()),
        };
        Some(QuickConnectEntry {
            id: format!("containers:direct:{trimmed}"),
            provider_id: "containers".to_string(),
            title: spec.display_label(),
            subtitle: spec.display_subtitle(),
            badge: Some(badge),
            icon_path: Some(IconName::Container.asset_path().to_string()),
            color_tag: None,
            favorite: false,
            is_direct: true,
            target: spec.to_session_target(),
            edit_command: None,
            delete_command: None,
        })
    }

    fn search_entries(&self, query: &str) -> Vec<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.starts_with('>') {
            return Vec::new();
        }
        let st = self.shared.read();
        if !st.active {
            return Vec::new();
        }

        let q_lower = trimmed.to_ascii_lowercase();
        let wants_logs = q_lower
            .split_whitespace()
            .any(|w| w == "logs" || w == "log");
        let filter_query: String = q_lower
            .split_whitespace()
            .filter(|&w| w != "logs" && w != "log")
            .collect::<Vec<_>>()
            .join(" ");

        let mut scored: Vec<(u32, QuickConnectEntry)> = Vec::new();
        let mode = if wants_logs {
            ContainerSessionMode::Logs
        } else {
            ContainerSessionMode::Exec
        };

        let active_is_local = !st.active_source.is_remote();
        collect_snapshot_entries(
            &st.snapshot,
            &st.config,
            None,
            mode,
            &filter_query,
            if active_is_local { 5 } else { 0 },
            &mut scored,
        );

        for remote in &st.available_remote_sessions {
            if let Some(remote_snap) = st.remote_snapshots.get(&remote.session_id) {
                let boost = if st.active_source.remote_session_id() == Some(remote.session_id) {
                    5
                } else {
                    0
                };
                collect_snapshot_entries(
                    remote_snap,
                    &st.config,
                    Some(remote),
                    mode,
                    &filter_query,
                    boost,
                    &mut scored,
                );
            }
        }

        scored.sort_by(|(sa, ea), (sb, eb)| {
            sb.cmp(sa).then_with(|| {
                ea.title
                    .to_ascii_lowercase()
                    .cmp(&eb.title.to_ascii_lowercase())
            })
        });

        scored.into_iter().map(|(_, entry)| entry).collect()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "quick-connect collector accepts snapshot, config, remote target, mode, query, boost, and output vector"
)]
fn collect_snapshot_entries(
    snapshot: &DiscoverySnapshot,
    config: &crate::model::ContainersPluginConfig,
    remote: Option<&RemoteSessionRef>,
    mode: ContainerSessionMode,
    filter_query: &str,
    active_boost: u32,
    out: &mut Vec<(u32, QuickConnectEntry)>,
) {
    let source_key = remote.map_or_else(|| "local".to_string(), |r| r.session_id.to_string());
    let remote_label = remote.map(|r| r.label.as_str());

    for container in snapshot.all_containers() {
        if !container.state.is_running() {
            continue;
        }
        let Some(score) = score_container(container, remote_label, filter_query) else {
            continue;
        };
        let spec = container.to_target_spec_for_source(mode, config, remote);
        let badge = match (mode, remote_label) {
            (ContainerSessionMode::Exec, Some(host)) => {
                format!("{} · {host}", container.runtime.display_name())
            }
            (ContainerSessionMode::Logs, Some(host)) => {
                format!("{} Logs · {host}", container.runtime.display_name())
            }
            (ContainerSessionMode::Exec, None) => container.runtime.display_name().to_string(),
            (ContainerSessionMode::Logs, None) => {
                format!("{} Logs", container.runtime.display_name())
            }
        };
        let subtitle = if container.image.is_empty() {
            match remote_label {
                Some(host) => format!("{host} · {}", container.short_id),
                None => container.short_id.clone(),
            }
        } else {
            match remote_label {
                Some(host) => format!("{host} · {} · {}", container.image, container.short_id),
                None => format!("{} · {}", container.image, container.short_id),
            }
        };
        out.push((
            score + active_boost,
            QuickConnectEntry {
                id: format!(
                    "containers:{source_key}:{}:{}:{}",
                    container.runtime.scheme(),
                    container.id,
                    mode.as_str()
                ),
                provider_id: "containers".to_string(),
                title: spec.display_label(),
                subtitle,
                badge: Some(badge),
                icon_path: Some(IconName::Container.asset_path().to_string()),
                color_tag: None,
                favorite: false,
                is_direct: false,
                target: spec.to_session_target(),
                edit_command: None,
                delete_command: None,
            },
        ));
    }

    for pod in &snapshot.kube_pods {
        if !pod.phase.is_running() {
            continue;
        }
        let Some(score) = score_pod(pod, remote_label, filter_query) else {
            continue;
        };
        let containers_iter: Vec<Option<String>> = if pod.containers.len() <= 1 {
            vec![pod.containers.first().cloned()]
        } else {
            pod.containers.iter().cloned().map(Some).collect()
        };
        for cname in containers_iter {
            let spec = pod.to_target_spec_for_source(cname.clone(), mode, config, remote);
            let badge = match (mode, remote_label) {
                (ContainerSessionMode::Exec, Some(host)) => {
                    format!("k8s · {host}/{}", pod.namespace)
                }
                (ContainerSessionMode::Logs, Some(host)) => {
                    format!("k8s Logs · {host}/{}", pod.namespace)
                }
                (ContainerSessionMode::Exec, None) => format!("k8s · {}", pod.namespace),
                (ContainerSessionMode::Logs, None) => format!("k8s Logs · {}", pod.namespace),
            };
            out.push((
                score + active_boost,
                QuickConnectEntry {
                    id: format!(
                        "containers:{source_key}:k8s:{}:{}:{}:{}",
                        pod.namespace,
                        pod.pod,
                        cname.as_deref().unwrap_or(""),
                        mode.as_str()
                    ),
                    provider_id: "containers".to_string(),
                    title: spec.display_label(),
                    subtitle: spec.display_subtitle(),
                    badge: Some(badge),
                    icon_path: Some(IconName::Container.asset_path().to_string()),
                    color_tag: None,
                    favorite: false,
                    is_direct: false,
                    target: spec.to_session_target(),
                    edit_command: None,
                    delete_command: None,
                },
            ));
        }
    }
}

fn score_container(c: &ContainerInfo, remote_label: Option<&str>, q: &str) -> Option<u32> {
    if q.is_empty() {
        return Some(50);
    }
    let fields: [(&str, u32); 6] = [
        (&c.name, 40),
        (&c.image, 25),
        (c.runtime.scheme(), 20),
        (&c.short_id, 20),
        (c.compose_project.as_deref().unwrap_or(""), 15),
        (remote_label.unwrap_or(""), 18),
    ];
    best_field_score(&fields, q)
}

fn score_pod(p: &KubePodInfo, remote_label: Option<&str>, q: &str) -> Option<u32> {
    if q.is_empty() {
        return Some(45);
    }
    let joined_containers = p.containers.join(" ");
    let fields: [(&str, u32); 6] = [
        (&p.pod, 40),
        (&p.namespace, 28),
        (&p.context, 22),
        (&joined_containers, 20),
        ("k8s kubernetes pod", 15),
        (remote_label.unwrap_or(""), 18),
    ];
    best_field_score(&fields, q)
}

fn best_field_score(fields: &[(&str, u32)], q: &str) -> Option<u32> {
    let mut best: Option<u32> = None;
    for &(field, weight) in fields {
        if field.is_empty() {
            continue;
        }
        let h = field.to_ascii_lowercase();
        let score = if h == q {
            Some(weight + 100)
        } else if h.starts_with(q) {
            Some(weight + 70)
        } else if h.contains(q) {
            Some(weight + 45)
        } else {
            None
        };
        if let Some(s) = score {
            best = Some(best.map_or(s, |cur| cur.max(s)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ContainerRuntime, ContainerState, KubePodPhase};

    #[test]
    fn quick_connect_parses_direct_uris_and_searches_running_targets() {
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            st.snapshot.docker_containers.push(ContainerInfo {
                runtime: ContainerRuntime::Docker,
                id: "1234567890abcdef".to_string(),
                short_id: "1234567890ab".to_string(),
                name: "billing-api".to_string(),
                image: "ghcr.io/org/billing:latest".to_string(),
                status: "Up 2h".to_string(),
                state: ContainerState::Running,
                ports: vec!["8080->8080/tcp".to_string()],
                compose_project: Some("billing".to_string()),
            });
            st.snapshot.docker_containers.push(ContainerInfo {
                runtime: ContainerRuntime::Docker,
                id: "deadbeef12345678".to_string(),
                short_id: "deadbeef1234".to_string(),
                name: "stopped-job".to_string(),
                image: "alpine:3".to_string(),
                status: "Exited (0)".to_string(),
                state: ContainerState::Exited,
                ports: Vec::new(),
                compose_project: None,
            });
            st.snapshot.kube_pods.push(KubePodInfo {
                context: "prod-eks".to_string(),
                namespace: "payments".to_string(),
                pod: "ledger-0".to_string(),
                containers: vec!["app".to_string(), "proxy".to_string()],
                container_statuses: Vec::new(),
                phase: KubePodPhase::Running,
                ready: "2/2".to_string(),
                node: Some("node-1".to_string()),
            });
        }

        let qc = ContainersQuickConnectProvider::new(shared);
        assert_eq!(qc.provider_id(), "containers");

        let direct = qc
            .parse_direct_target("docker://billing-api/logs?tail=50")
            .expect("direct docker URI");
        assert!(direct.is_direct);
        assert_eq!(direct.target.transport_id, "docker");

        let direct_k8s = qc
            .parse_direct_target("k8s://prod-eks@payments/ledger-0/app")
            .expect("direct k8s URI");
        assert_eq!(direct_k8s.target.transport_id, "k8s");
        assert!(qc.parse_direct_target(">commands").is_none());

        // Exited container is excluded from quick-connect
        let all = qc.search_entries("");
        assert_eq!(all.len(), 3); // 1 running docker + 2 containers in running pod
        assert!(all.iter().all(|e| !e.title.contains("stopped-job")));

        let log_hits = qc.search_entries("billing logs");
        assert_eq!(log_hits.len(), 1);
        assert_eq!(log_hits[0].title, "billing-api (logs)");

        let meta = qc.provider_meta();
        assert_eq!(meta.provider_id, "containers");
        assert_eq!(
            meta.transport_schemes,
            vec!["docker", "podman", "nerdctl", "k8s"]
        );
        assert_eq!(
            meta.primary_create_command.as_ref().map(CommandId::as_str),
            Some(CMD_TOGGLE_SIDEBAR)
        );
        assert_eq!(
            meta.refresh_command.as_ref().map(CommandId::as_str),
            Some(CMD_REFRESH)
        );
        assert!(meta.show_when_empty_in_filter);

        let actions = qc.create_actions();
        assert_eq!(actions.len(), 1);
        assert_eq!(actions[0].command_id.as_str(), CMD_TOGGLE_SIDEBAR);
    }

    #[test]
    fn quick_connect_includes_and_filters_remote_containers_and_pods() {
        let remote_sid = pawsh_core::SessionId::new();
        let remote_ref = RemoteSessionRef {
            session_id: remote_sid,
            label: "prod-eu".to_string(),
            subtitle: Some("ops@10.2.0.1".to_string()),
        };
        let shared = Arc::new(RwLock::new(ContainersSharedState::default()));
        {
            let mut st = shared.write();
            st.active = true;
            st.active_source = crate::model::DiscoverySource::Remote(remote_ref.clone());
            st.available_remote_sessions.push(remote_ref);
            let mut remote_snap = DiscoverySnapshot::default();
            remote_snap.docker_containers.push(ContainerInfo {
                runtime: ContainerRuntime::Docker,
                id: "abcdef1234567890".to_string(),
                short_id: "abcdef123456".to_string(),
                name: "gateway".to_string(),
                image: "envoy:1.30".to_string(),
                status: "Up 5h".to_string(),
                state: ContainerState::Running,
                ports: Vec::new(),
                compose_project: None,
            });
            st.remote_snapshots.insert(remote_sid, remote_snap);
        }

        let qc = ContainersQuickConnectProvider::new(shared);
        let hits = qc.search_entries("prod-eu");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "gateway @ prod-eu");
        assert_eq!(hits[0].badge.as_deref(), Some("Docker · prod-eu"));
        let decoded = crate::model::ContainerTargetSpec::from_session_target(&hits[0].target)
            .expect("decode remote target");
        assert_eq!(decoded.remote_session_id(), Some(remote_sid));
    }
}
