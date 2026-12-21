//! Zero-coupling [`QuickConnectProvider`] contributing discovered Docker/Podman containers,
//! Kubernetes pods, and direct `docker://` / `podman://` / `k8s://` targets to the Command Palette.

use crate::model::{ContainerInfo, ContainerSessionMode, KubePodInfo, parse_container_uri};
use crate::plugin::ContainersSharedState;
use parking_lot::RwLock;
use pawsh_plugin_api::{QuickConnectEntry, QuickConnectProvider};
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

    fn parse_direct_target(&self, query: &str) -> Option<QuickConnectEntry> {
        let trimmed = query.trim();
        if trimmed.is_empty() || trimmed.starts_with('>') {
            return None;
        }
        let lower = trimmed.to_ascii_lowercase();
        if !(lower.starts_with("docker://")
            || lower.starts_with("podman://")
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
            icon_path: Some(IconName::Layers.asset_path().to_string()),
            color_tag: None,
            favorite: false,
            is_direct: true,
            target: spec.to_session_target(),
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

        for container in st.snapshot.all_containers() {
            if !container.state.is_running() {
                continue;
            }
            let Some(score) = score_container(container, &filter_query) else {
                continue;
            };
            let mode = if wants_logs {
                ContainerSessionMode::Logs
            } else {
                ContainerSessionMode::Exec
            };
            let spec = container.to_target_spec(mode, &st.config);
            let badge = match mode {
                ContainerSessionMode::Exec => container.runtime.display_name().to_string(),
                ContainerSessionMode::Logs => format!("{} Logs", container.runtime.display_name()),
            };
            let subtitle = if container.image.is_empty() {
                container.short_id.clone()
            } else {
                format!("{} · {}", container.image, container.short_id)
            };
            scored.push((
                score,
                QuickConnectEntry {
                    id: format!(
                        "containers:{}:{}:{}",
                        container.runtime.scheme(),
                        container.id,
                        mode.as_str()
                    ),
                    provider_id: "containers".to_string(),
                    title: spec.display_label(),
                    subtitle,
                    badge: Some(badge),
                    icon_path: Some(IconName::Layers.asset_path().to_string()),
                    color_tag: None,
                    favorite: false,
                    is_direct: false,
                    target: spec.to_session_target(),
                },
            ));
        }

        for pod in &st.snapshot.kube_pods {
            if !pod.phase.is_running() {
                continue;
            }
            let Some(score) = score_pod(pod, &filter_query) else {
                continue;
            };
            let mode = if wants_logs {
                ContainerSessionMode::Logs
            } else {
                ContainerSessionMode::Exec
            };
            let containers_iter: Vec<Option<String>> = if pod.containers.len() <= 1 {
                vec![pod.containers.first().cloned()]
            } else {
                pod.containers.iter().cloned().map(Some).collect()
            };
            for cname in containers_iter {
                let spec = pod.to_target_spec(cname.clone(), mode, &st.config);
                let badge = match mode {
                    ContainerSessionMode::Exec => format!("k8s · {}", pod.namespace),
                    ContainerSessionMode::Logs => format!("k8s Logs · {}", pod.namespace),
                };
                scored.push((
                    score,
                    QuickConnectEntry {
                        id: format!(
                            "containers:k8s:{}:{}:{}:{}",
                            pod.namespace,
                            pod.pod,
                            cname.as_deref().unwrap_or(""),
                            mode.as_str()
                        ),
                        provider_id: "containers".to_string(),
                        title: spec.display_label(),
                        subtitle: spec.display_subtitle(),
                        badge: Some(badge),
                        icon_path: Some(IconName::Layers.asset_path().to_string()),
                        color_tag: None,
                        favorite: false,
                        is_direct: false,
                        target: spec.to_session_target(),
                    },
                ));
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

fn score_container(c: &ContainerInfo, q: &str) -> Option<u32> {
    if q.is_empty() {
        return Some(50);
    }
    let fields: [(&str, u32); 5] = [
        (&c.name, 40),
        (&c.image, 25),
        (c.runtime.scheme(), 20),
        (&c.short_id, 20),
        (c.compose_project.as_deref().unwrap_or(""), 15),
    ];
    best_field_score(&fields, q)
}

fn score_pod(p: &KubePodInfo, q: &str) -> Option<u32> {
    if q.is_empty() {
        return Some(45);
    }
    let joined_containers = p.containers.join(" ");
    let fields: [(&str, u32); 5] = [
        (&p.pod, 40),
        (&p.namespace, 28),
        (&p.context, 22),
        (&joined_containers, 20),
        ("k8s kubernetes pod", 15),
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
    }
}
