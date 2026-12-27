//! Docker Compose service and Kubernetes kubeconfig context/namespace providers.

use super::DynamicCandidate;
use super::MAX_READ_FILE_BYTES;
use super::package_managers::find_ancestor_file;
use super::read_bounded_utf8;
use super::strip_yaml_comment;
use crate::types::CompletionKind;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;

// --- Docker Compose services ---

pub fn collect_docker_compose_services(cwd: &Path) -> Vec<DynamicCandidate> {
    let Some(compose) = find_ancestor_file(
        cwd,
        &[
            "compose.yaml",
            "compose.yml",
            "docker-compose.yaml",
            "docker-compose.yml",
        ],
    ) else {
        return Vec::new();
    };
    let Some(content) = read_bounded_utf8(&compose, MAX_READ_FILE_BYTES) else {
        return Vec::new();
    };
    parse_docker_compose_services(&content)
}

pub fn parse_docker_compose_services(content: &str) -> Vec<DynamicCandidate> {
    let mut in_services = false;
    let mut service_indent: Option<usize> = None;
    let mut services: Vec<(String, Option<String>)> = Vec::new();
    let mut current_idx: Option<usize> = None;

    for raw_line in content.lines() {
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed == "..." {
            continue;
        }
        let indent = raw_line.bytes().take_while(|&b| b == b' ').count();

        if indent == 0 {
            if trimmed == "services:" {
                in_services = true;
                service_indent = None;
            } else {
                in_services = false;
            }
            current_idx = None;
            continue;
        }

        if !in_services {
            continue;
        }

        let expected_indent = *service_indent.get_or_insert(indent);
        if indent == expected_indent {
            current_idx = None;
            if let Some((raw_key, _)) = trimmed.split_once(':') {
                let name = raw_key.trim().trim_matches(['"', '\'']);
                if !name.is_empty() && !name.starts_with("x-") && !name.starts_with('-') {
                    if let Some(pos) = services.iter().position(|(s, _)| s == name) {
                        current_idx = Some(pos);
                    } else {
                        services.push((name.to_string(), None));
                        current_idx = Some(services.len() - 1);
                    }
                }
            }
        } else if indent > expected_indent
            && let Some(idx) = current_idx
            && services[idx].1.is_none()
            && let Some((k, v)) = trimmed.split_once(':')
            && matches!(k.trim(), "image" | "container_name")
        {
            let val = v.trim().trim_matches(['"', '\'']);
            if !val.is_empty() {
                services[idx].1 = Some(val.to_string());
            }
        }
    }

    services
        .into_iter()
        .map(|(name, image)| DynamicCandidate {
            label: name.clone(),
            insert_text: name,
            kind: CompletionKind::Target,
            detail: Some("service".to_string()),
            description: image.unwrap_or_else(|| "Docker Compose service".to_string()),
            source_tag: "compose",
            append_space: true,
            is_primary: false,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 4. Cloud & System Providers (Kubernetes, Systemd, Signals, EnvVars, Commands)
// ---------------------------------------------------------------------------

pub(super) fn resolve_kubeconfig_paths() -> Vec<PathBuf> {
    if let Ok(env_val) = std::env::var("KUBECONFIG") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let paths: Vec<PathBuf> = env_val
            .split(sep)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .collect();
        if !paths.is_empty() {
            return paths;
        }
    }
    dirs::home_dir().map_or_default(|h| vec![h.join(".kube").join("config")])
}

pub(super) fn collect_default_kube_contexts() -> Vec<DynamicCandidate> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for path in resolve_kubeconfig_paths() {
        if let Some(text) = read_bounded_utf8(&path, MAX_READ_FILE_BYTES) {
            for cand in parse_kubeconfig_contexts(&text) {
                if seen.insert(cand.label.clone()) {
                    out.push(cand);
                }
            }
        }
    }
    out
}

pub(super) fn collect_default_kube_namespaces() -> Vec<DynamicCandidate> {
    let mut combined = String::new();
    for path in resolve_kubeconfig_paths() {
        if let Some(text) = read_bounded_utf8(&path, MAX_READ_FILE_BYTES) {
            combined.push_str(&text);
            combined.push('\n');
        }
    }
    parse_kubeconfig_namespaces(&combined)
}

#[derive(Default)]
struct KubeContextRecord {
    name: Option<String>,
    cluster: Option<String>,
    namespace: Option<String>,
}

fn parse_kubeconfig_records(content: &str) -> (Option<String>, Vec<KubeContextRecord>) {
    let mut current_context: Option<String> = None;
    let mut in_contexts = false;
    let mut records: Vec<KubeContextRecord> = Vec::new();
    let mut cur_record: Option<KubeContextRecord> = None;

    for raw_line in content.lines() {
        let stripped = strip_yaml_comment(raw_line);
        let trimmed = stripped.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = raw_line.bytes().take_while(|&b| b == b' ').count();

        let is_dash_item = trimmed
            .strip_prefix('-')
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace));

        if indent == 0 && !(in_contexts && is_dash_item) {
            if let Some(rec) = cur_record.take() {
                records.push(rec);
            }
            if let Some(val) = trimmed.strip_prefix("current-context:") {
                let v = val.trim().trim_matches(['"', '\'']);
                if !v.is_empty() {
                    current_context = Some(v.to_string());
                }
                in_contexts = false;
            } else {
                in_contexts = trimmed == "contexts:";
            }
            continue;
        }

        if !in_contexts {
            continue;
        }

        if is_dash_item && let Some(after_dash) = trimmed.strip_prefix('-') {
            if let Some(rec) = cur_record.take() {
                records.push(rec);
            }
            let mut rec = KubeContextRecord::default();
            let rest = after_dash.trim();
            if let Some((k, v)) = rest.split_once(':') {
                apply_kube_context_kv(&mut rec, k.trim(), v.trim().trim_matches(['"', '\'']));
            }
            cur_record = Some(rec);
            continue;
        }

        if let Some(ref mut rec) = cur_record
            && let Some((k, v)) = trimmed.split_once(':')
        {
            apply_kube_context_kv(rec, k.trim(), v.trim().trim_matches(['"', '\'']));
        }
    }

    if let Some(rec) = cur_record {
        records.push(rec);
    }

    (current_context, records)
}

fn apply_kube_context_kv(rec: &mut KubeContextRecord, key: &str, val: &str) {
    if val.is_empty() {
        return;
    }
    match key {
        "name" => rec.name = Some(val.to_string()),
        "cluster" => rec.cluster = Some(val.to_string()),
        "namespace" => rec.namespace = Some(val.to_string()),
        _ => {}
    }
}

/// Parses Kubernetes contexts from kubeconfig YAML text, placing `current-context` first.
pub fn parse_kubeconfig_contexts(content: &str) -> Vec<DynamicCandidate> {
    let (current_context, records) = parse_kubeconfig_records(content);
    let mut items: Vec<DynamicCandidate> = records
        .into_iter()
        .filter_map(|rec| {
            let name = rec.name?;
            let is_current = current_context.as_deref() == Some(name.as_str());
            let mut desc_parts = Vec::new();
            if let Some(cluster) = rec.cluster {
                desc_parts.push(format!("cluster: {cluster}"));
            }
            if let Some(ns) = rec.namespace {
                desc_parts.push(format!("ns: {ns}"));
            }
            let description = if desc_parts.is_empty() {
                "Kubernetes context".to_string()
            } else {
                desc_parts.join(" • ")
            };
            Some(DynamicCandidate {
                label: name.clone(),
                insert_text: name,
                kind: CompletionKind::Host,
                detail: Some(if is_current { "current" } else { "context" }.to_string()),
                description,
                source_tag: "kube",
                append_space: true,
                is_primary: is_current,
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.is_primary
            .cmp(&a.is_primary)
            .then_with(|| a.label.cmp(&b.label))
    });
    items
}

/// Parses Kubernetes namespaces from kubeconfig contexts + standard system namespaces.
pub fn parse_kubeconfig_namespaces(content: &str) -> Vec<DynamicCandidate> {
    let (current_context, records) = parse_kubeconfig_records(content);
    let active_ns = records
        .iter()
        .find(|r| r.name.as_deref() == current_context.as_deref())
        .and_then(|r| r.namespace.clone());

    let mut seen = HashSet::new();
    let mut out = Vec::new();

    if let Some(ref ns) = active_ns
        && seen.insert(ns.clone())
    {
        out.push(DynamicCandidate {
            label: ns.clone(),
            insert_text: ns.clone(),
            kind: CompletionKind::ArgValue,
            detail: Some("current".to_string()),
            description: "Active context namespace".to_string(),
            source_tag: "kube",
            append_space: true,
            is_primary: true,
        });
    }

    for rec in records {
        if let Some(ns) = rec.namespace
            && seen.insert(ns.clone())
        {
            out.push(DynamicCandidate {
                label: ns.clone(),
                insert_text: ns,
                kind: CompletionKind::ArgValue,
                detail: Some("namespace".to_string()),
                description: "Configured Kubernetes namespace".to_string(),
                source_tag: "kube",
                append_space: true,
                is_primary: false,
            });
        }
    }

    for builtin in ["default", "kube-system", "kube-public", "kube-node-lease"] {
        if seen.insert(builtin.to_string()) {
            out.push(DynamicCandidate {
                label: builtin.to_string(),
                insert_text: builtin.to_string(),
                kind: CompletionKind::ArgValue,
                detail: Some("namespace".to_string()),
                description: "Standard Kubernetes namespace".to_string(),
                source_tag: "kube",
                append_space: true,
                is_primary: builtin == "default",
            });
        }
    }
    out
}
