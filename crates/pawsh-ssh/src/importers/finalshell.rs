//! FinalShell `conn/*.json` connection file and directory importer.

use crate::importers::{
    ImportError, ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost,
    clean_opt_str,
};
use crate::types::{ProxyConfig, ProxyKind};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Imports one or more FinalShell connection objects from a JSON string.
pub fn import_finalshell_json_str(
    content: &str,
    default_group: Option<&str>,
) -> Result<ImportReport, ImportError> {
    let root: Value =
        serde_json::from_str(content.trim_start_matches('\u{feff}')).map_err(|e| {
            ImportError::Parse {
                format: ImportSourceFormat::FinalShell.display_name(),
                message: e.to_string(),
            }
        })?;

    let mut report = ImportReport::new(ImportSourceFormat::FinalShell);
    let empty_folders = HashMap::new();

    match &root {
        Value::Object(_) => {
            parse_finalshell_entry(&root, default_group, &empty_folders, &mut report);
        }
        Value::Array(items) => {
            for item in items {
                parse_finalshell_entry(item, default_group, &empty_folders, &mut report);
            }
        }
        _ => {
            return Err(ImportError::Parse {
                format: ImportSourceFormat::FinalShell.display_name(),
                message: "expected FinalShell JSON object or array".to_string(),
            });
        }
    }

    Ok(report)
}

/// Recursively imports FinalShell `conn/*.json` connection files from `conn_dir`, resolving
/// folder/group metadata (`folder.json` or `type == "folder"` entries) when present.
pub fn import_finalshell_dir(conn_dir: &Path) -> Result<ImportReport, ImportError> {
    let mut report = ImportReport::new(ImportSourceFormat::FinalShell);
    let mut json_files: Vec<(PathBuf, Option<String>)> = Vec::new();
    let mut stack: Vec<(PathBuf, Option<String>)> = vec![(conn_dir.to_path_buf(), None)];

    while let Some((dir, rel_group)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|source| ImportError::Io {
            path: dir.clone(),
            source,
        })?;
        let mut children: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        children.sort();

        for path in children {
            if path.is_dir() {
                let name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .trim();
                let next_group = match (&rel_group, name.is_empty()) {
                    (_, true) => rel_group.clone(),
                    (Some(p), false) => Some(format!("{p}/{name}")),
                    (None, false) => Some(name.to_string()),
                };
                stack.push((path, next_group));
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                json_files.push((path, rel_group.clone()));
            }
        }
    }

    // First pass: collect folder id -> name mappings from `folder.json` or folder entries.
    let mut parsed_files: Vec<(PathBuf, Option<String>, Value)> = Vec::new();
    let mut folder_raw: HashMap<String, (String, Option<String>)> = HashMap::new();

    for (path, rel_group) in json_files {
        let raw = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(err) => {
                report.skipped += 1;
                report.warnings.push(ImportWarning::new(
                    Some(path.display().to_string()),
                    format!("failed to read FinalShell JSON: {err}"),
                ));
                continue;
            }
        };
        let Ok(val) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) else {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                Some(path.display().to_string()),
                "invalid JSON in FinalShell connection file",
            ));
            continue;
        };

        collect_finalshell_folders(&val, &mut folder_raw);
        parsed_files.push((path, rel_group, val));
    }

    let folder_paths = resolve_folder_hierarchy(&folder_raw);

    // Second pass: import all SSH connection objects.
    for (_path, rel_group, val) in parsed_files {
        match &val {
            Value::Object(_) => {
                parse_finalshell_entry(&val, rel_group.as_deref(), &folder_paths, &mut report);
            }
            Value::Array(items) => {
                for item in items {
                    parse_finalshell_entry(item, rel_group.as_deref(), &folder_paths, &mut report);
                }
            }
            _ => {}
        }
    }

    Ok(report)
}

fn collect_finalshell_folders(val: &Value, out: &mut HashMap<String, (String, Option<String>)>) {
    match val {
        Value::Object(map) => {
            let is_folder = map
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("folder"))
                || (map.contains_key("id")
                    && map.contains_key("name")
                    && !map.contains_key("host"));
            if is_folder
                && let Some(id) = map.get("id").and_then(Value::as_str)
                && let Some(name) = map.get("name").and_then(Value::as_str)
            {
                let parent = map
                    .get("parent_id")
                    .and_then(Value::as_str)
                    .filter(|p| !p.is_empty() && *p != "0" && *p != "root")
                    .map(ToString::to_string);
                out.insert(id.to_string(), (name.to_string(), parent));
            }
            if let Some(arr) = map.get("folders").and_then(Value::as_array) {
                for f in arr {
                    collect_finalshell_folders(f, out);
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_finalshell_folders(item, out);
            }
        }
        _ => {}
    }
}

fn resolve_folder_hierarchy(
    raw: &HashMap<String, (String, Option<String>)>,
) -> HashMap<String, String> {
    let mut resolved = HashMap::new();
    for id in raw.keys() {
        let mut chain = Vec::new();
        let mut cur = Some(id.as_str());
        let mut depth = 0usize;
        while let Some(c) = cur {
            if depth >= 16 {
                break;
            }
            depth += 1;
            if let Some((name, parent)) = raw.get(c) {
                chain.push(name.clone());
                cur = parent.as_deref();
            } else {
                break;
            }
        }
        chain.reverse();
        resolved.insert(id.clone(), chain.join("/"));
    }
    resolved
}

fn parse_finalshell_entry(
    val: &Value,
    default_group: Option<&str>,
    folder_paths: &HashMap<String, String>,
    report: &mut ImportReport,
) {
    let Some(obj) = val.as_object() else {
        return;
    };

    // Skip folder descriptor objects cleanly without warning.
    if obj
        .get("type")
        .and_then(Value::as_str)
        .is_some_and(|t| t.eq_ignore_ascii_case("folder"))
    {
        return;
    }

    // FinalShell protocol type: 100 or "ssh" = SSH; 101 or "rdp" = RDP, etc.
    if let Some(t_num) = obj.get("type").and_then(Value::as_i64)
        && t_num != 100
        && t_num != 0
    {
        report.skipped += 1;
        report.warnings.push(ImportWarning::new(
            obj.get("name")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            format!("skipped non-SSH FinalShell connection type {t_num}"),
        ));
        return;
    }
    if let Some(t_str) = obj
        .get("type")
        .or_else(|| obj.get("protocol"))
        .and_then(Value::as_str)
        && !t_str.eq_ignore_ascii_case("ssh")
        && !t_str.eq_ignore_ascii_case("sftp")
    {
        report.skipped += 1;
        report.warnings.push(ImportWarning::new(
            obj.get("name")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            format!("skipped non-SSH FinalShell protocol '{t_str}'"),
        ));
        return;
    }

    let Some(host) = clean_opt_str(
        obj.get("host")
            .or_else(|| obj.get("hostname"))
            .and_then(Value::as_str),
    ) else {
        return;
    };

    let name =
        clean_opt_str(obj.get("name").and_then(Value::as_str)).unwrap_or_else(|| host.clone());
    let port = obj
        .get("port")
        .and_then(|v| {
            v.as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u16>().ok()))
        })
        .filter(|&p| p > 0)
        .unwrap_or(22);
    let username = clean_opt_str(
        obj.get("user_name")
            .or_else(|| obj.get("username"))
            .or_else(|| obj.get("user"))
            .and_then(Value::as_str),
    );

    let group = clean_opt_str(obj.get("parent_id").and_then(Value::as_str))
        .and_then(|pid| folder_paths.get(&pid).cloned())
        .or_else(|| clean_opt_str(obj.get("group").and_then(Value::as_str)))
        .or_else(|| default_group.map(ToString::to_string));

    let notes = clean_opt_str(
        obj.get("description")
            .or_else(|| obj.get("notes"))
            .and_then(Value::as_str),
    );
    let startup_command = clean_opt_str(
        obj.get("exec_command")
            .or_else(|| obj.get("startup_command"))
            .and_then(Value::as_str),
    );
    let jump_host = clean_opt_str(
        obj.get("jump_host")
            .or_else(|| obj.get("proxy_jump"))
            .and_then(Value::as_str),
    );
    let forward_agent = obj
        .get("agent_forwarding")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let forward_x11 = obj
        .get("x11_forwarding")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let auth_type = obj.get("authentication_type");
    let key_ref = clean_opt_str(
        obj.get("private_key")
            .or_else(|| obj.get("key_path"))
            .or_else(|| obj.get("secret_key_id"))
            .and_then(Value::as_str),
    );

    let auth = match auth_type.and_then(Value::as_i64) {
        Some(1) => ImportedAuthHint::Password,
        Some(2) => match key_ref {
            Some(k) if k.contains('/') || k.contains('\\') || k.starts_with('~') => {
                ImportedAuthHint::PrivateKey {
                    path: Some(PathBuf::from(k)),
                    key_name: None,
                    passphrase_protected: false,
                }
            }
            Some(k) => ImportedAuthHint::PrivateKey {
                path: None,
                key_name: Some(k),
                passphrase_protected: false,
            },
            None => ImportedAuthHint::PrivateKey {
                path: None,
                key_name: None,
                passphrase_protected: false,
            },
        },
        Some(3) => ImportedAuthHint::KeyboardInteractive,
        _ => match key_ref {
            Some(k) if k.contains('/') || k.contains('\\') || k.starts_with('~') => {
                ImportedAuthHint::PrivateKey {
                    path: Some(PathBuf::from(k)),
                    key_name: None,
                    passphrase_protected: false,
                }
            }
            Some(k) => ImportedAuthHint::PrivateKey {
                path: None,
                key_name: Some(k),
                passphrase_protected: false,
            },
            None if obj
                .get("password")
                .and_then(Value::as_str)
                .is_some_and(|p| !p.is_empty()) =>
            {
                ImportedAuthHint::Password
            }
            None => ImportedAuthHint::Auto,
        },
    };

    let proxy = parse_finalshell_proxy(obj);

    report.hosts.push(ImportedHost {
        name,
        host,
        port,
        username,
        group,
        tags: Vec::new(),
        jump_host,
        proxy_command: None,
        proxy,
        auth,
        forward_agent,
        forward_x11,
        startup_command,
        notes,
        source_format: ImportSourceFormat::FinalShell,
    });
}

fn parse_finalshell_proxy(obj: &serde_json::Map<String, Value>) -> Option<ProxyConfig> {
    let host = clean_opt_str(obj.get("proxy_host").and_then(Value::as_str))?;
    let port = obj
        .get("proxy_port")
        .and_then(Value::as_u64)
        .and_then(|n| u16::try_from(n).ok())
        .filter(|&p| p > 0)
        .unwrap_or(1080);
    let kind = match obj
        .get("proxy_type")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("http" | "https") => ProxyKind::HttpConnect,
        _ => ProxyKind::Socks5,
    };
    let username = clean_opt_str(obj.get("proxy_user").and_then(Value::as_str));
    Some(ProxyConfig {
        kind,
        host,
        port,
        auth_required: username.is_some(),
        username,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn imports_finalshell_conn_dir_with_folders_keys_and_skips_rdp() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("pawsh-finalshell-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("folder.json"),
            r#"{"folders":[{"id":"f1","name":"Cloud"},{"id":"f2","name":"Aliyun","parent_id":"f1"}]}"#,
        )
        .unwrap();

        std::fs::write(
            dir.join("1001_connect_config.json"),
            r#"{
                "name": "ecs-prod-01",
                "host": "47.98.10.22",
                "port": 2222,
                "user_name": "root",
                "authentication_type": 2,
                "secret_key_id": "key-ecs-prod",
                "parent_id": "f2",
                "type": 100,
                "description": "Hangzhou ECS",
                "proxy_host": "127.0.0.1",
                "proxy_port": 7890,
                "proxy_type": "socks5"
            }"#,
        )
        .unwrap();

        std::fs::write(
            dir.join("1002_connect_config.json"),
            r#"{
                "name": "win-rdp",
                "host": "10.0.0.88",
                "port": 3389,
                "type": 101
            }"#,
        )
        .unwrap();

        let report = import_finalshell_dir(&dir).unwrap();
        assert_eq!(report.format, Some(ImportSourceFormat::FinalShell));
        assert_eq!(report.hosts.len(), 1);
        assert_eq!(report.skipped, 1);

        let ecs = &report.hosts[0];
        assert_eq!(ecs.name, "ecs-prod-01");
        assert_eq!(ecs.host, "47.98.10.22");
        assert_eq!(ecs.port, 2222);
        assert_eq!(ecs.username.as_deref(), Some("root"));
        assert_eq!(ecs.group.as_deref(), Some("Cloud/Aliyun"));
        assert_eq!(ecs.notes.as_deref(), Some("Hangzhou ECS"));
        assert_eq!(
            ecs.auth,
            ImportedAuthHint::PrivateKey {
                path: None,
                key_name: Some("key-ecs-prod".into()),
                passphrase_protected: false,
            }
        );
        assert_eq!(
            ecs.proxy,
            Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".into(),
                port: 7890,
                username: None,
                auth_required: false,
            })
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
