//! Termius JSON and CSV SSH host export importers.

use crate::importers::{
    ImportError, ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost,
    clean_opt_str,
};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// Imports SSH hosts from a Termius JSON export string.
pub fn import_termius_json(content: &str) -> Result<ImportReport, ImportError> {
    let root: Value =
        serde_json::from_str(content.trim_start_matches('\u{feff}')).map_err(|e| {
            ImportError::Parse {
                format: ImportSourceFormat::TermiusJson.display_name(),
                message: e.to_string(),
            }
        })?;

    let mut report = ImportReport::new(ImportSourceFormat::TermiusJson);

    // Optional lookup tables for groups, identities/keys, and host-id jump chains.
    let group_paths = build_group_map(&root);
    let key_names = build_key_map(&root);

    let hosts_array: &[Value] = if let Some(arr) = root.as_array() {
        arr
    } else if let Some(arr) = root.get("hosts").and_then(Value::as_array) {
        arr
    } else if let Some(arr) = root.get("data").and_then(Value::as_array) {
        arr
    } else {
        return Err(ImportError::Parse {
            format: ImportSourceFormat::TermiusJson.display_name(),
            message: "expected top-level JSON array or object containing 'hosts'".to_string(),
        });
    };

    // Map host id -> display/address so Termius `chain` jump references resolve cleanly.
    let mut host_id_map: HashMap<String, String> = HashMap::new();
    for item in hosts_array {
        if let Some(id) = json_str(item, &["id", "uuid"])
            && let Some(target) = json_str(item, &["label", "name", "address", "hostname", "host"])
        {
            host_id_map.insert(id.to_string(), target.to_string());
        }
    }

    for (idx, item) in hosts_array.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            report.skipped += 1;
            continue;
        };

        if let Some(proto) = json_str(item, &["protocol", "type"])
            && !proto.eq_ignore_ascii_case("ssh")
            && !proto.eq_ignore_ascii_case("sftp")
        {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                json_str(item, &["label", "name"]).map(ToString::to_string),
                format!("skipped non-SSH protocol '{proto}'"),
            ));
            continue;
        }

        let Some(host) = clean_opt_str(json_str(item, &["address", "hostname", "host", "ip"]))
        else {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                json_str(item, &["label", "name"]).map(ToString::to_string),
                format!("entry #{idx} missing hostname/address"),
            ));
            continue;
        };

        let name =
            clean_opt_str(json_str(item, &["label", "name"])).unwrap_or_else(|| host.clone());
        let port = json_port(item, &["port", "ssh_port"]).unwrap_or(22);
        let username = clean_opt_str(json_str(item, &["username", "user", "login"]));

        let group = resolve_termius_group(item, &group_paths);
        let tags = parse_json_tags(item);
        let jump_host = resolve_termius_jump(item, &host_id_map);
        let forward_agent =
            json_bool(item, &["agent_forwarding", "forward_agent", "use_agent"]).unwrap_or(false);
        let forward_x11 = json_bool(item, &["x11_forwarding", "forward_x11"]).unwrap_or(false);
        let startup_command = clean_opt_str(json_str(
            item,
            &["startup_command", "startup_snippet", "command"],
        ));
        let notes = clean_opt_str(json_str(item, &["notes", "comment", "description"]));
        let proxy_command = clean_opt_str(json_str(item, &["proxy_command"]));
        let auth = resolve_termius_auth(obj, &key_names, forward_agent);

        report.hosts.push(ImportedHost {
            name,
            host,
            port,
            username,
            group,
            tags,
            jump_host,
            proxy_command,
            proxy: None,
            auth,
            forward_agent,
            forward_x11,
            startup_command,
            notes,
            source_format: ImportSourceFormat::TermiusJson,
        });
    }

    Ok(report)
}

/// Returns `true` when `content` looks like a Termius CSV export header.
pub(crate) fn looks_like_termius_csv(content: &str) -> bool {
    let Some(first_line) = content.lines().next() else {
        return false;
    };
    let lower = first_line.to_ascii_lowercase();
    (lower.contains("hostname") || lower.contains("address"))
        && (lower.contains("label") || lower.contains("groups") || lower.contains("username"))
}

/// Imports SSH hosts from a Termius CSV export string (RFC 4180 compliant).
pub fn import_termius_csv(content: &str) -> Result<ImportReport, ImportError> {
    let cleaned = content.trim_start_matches('\u{feff}');
    let rows = parse_csv_rows(cleaned);
    let Some((header_row, data_rows)) = rows.split_first() else {
        return Err(ImportError::Parse {
            format: ImportSourceFormat::TermiusCsv.display_name(),
            message: "CSV input is empty".to_string(),
        });
    };

    let col_idx = |candidates: &[&str]| -> Option<usize> {
        header_row.iter().position(|col| {
            let norm = col.trim().to_ascii_lowercase();
            candidates.iter().any(|c| norm == *c)
        })
    };

    let host_col =
        col_idx(&["hostname", "hostname/ip", "address", "host", "ip"]).ok_or_else(|| {
            ImportError::Parse {
                format: ImportSourceFormat::TermiusCsv.display_name(),
                message: "CSV header missing required Hostname/Address column".to_string(),
            }
        })?;

    let label_col = col_idx(&["label", "name", "title"]);
    let group_col = col_idx(&["groups", "group", "folder"]);
    let tags_col = col_idx(&["tags", "tag"]);
    let port_col = col_idx(&["port", "ssh port"]);
    let user_col = col_idx(&["username", "user", "login"]);
    let proto_col = col_idx(&["protocol", "type"]);
    let key_col = col_idx(&["ssh key", "key", "identity", "identity_file", "private key"]);
    let jump_col = col_idx(&["jump host", "proxyjump", "chain", "bastion"]);
    let agent_col = col_idx(&["agent forwarding", "forward_agent", "agent"]);
    let notes_col = col_idx(&["notes", "comment", "description"]);

    let mut report = ImportReport::new(ImportSourceFormat::TermiusCsv);

    for (row_idx, row) in data_rows.iter().enumerate() {
        if row.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        let get = |opt_col: Option<usize>| -> Option<&str> {
            opt_col.and_then(|c| row.get(c)).map(String::as_str)
        };

        if let Some(proto) = clean_opt_str(get(proto_col))
            && !proto.eq_ignore_ascii_case("ssh")
            && !proto.eq_ignore_ascii_case("sftp")
        {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                clean_opt_str(get(label_col)),
                format!(
                    "skipped non-SSH protocol '{proto}' on CSV row {}",
                    row_idx + 2
                ),
            ));
            continue;
        }

        let Some(host) = clean_opt_str(get(Some(host_col))) else {
            report.skipped += 1;
            continue;
        };
        let name = clean_opt_str(get(label_col)).unwrap_or_else(|| host.clone());
        let port = clean_opt_str(get(port_col))
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(22);
        let username = clean_opt_str(get(user_col));
        let group = clean_opt_str(get(group_col));
        let tags = clean_opt_str(get(tags_col)).map_or_default(|raw| {
            raw.split([',', ';'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect::<Vec<_>>()
        });
        let jump_host = clean_opt_str(get(jump_col));
        let forward_agent = clean_opt_str(get(agent_col))
            .is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "yes" | "1"));
        let notes = clean_opt_str(get(notes_col));
        let auth = match clean_opt_str(get(key_col)) {
            Some(key_ref) => {
                let is_path =
                    key_ref.contains('/') || key_ref.contains('\\') || key_ref.starts_with('~');
                ImportedAuthHint::PrivateKey {
                    path: is_path.then(|| PathBuf::from(&key_ref)),
                    key_name: (!is_path).then_some(key_ref),
                    passphrase_protected: false,
                }
            }
            None if forward_agent => ImportedAuthHint::Agent,
            None => ImportedAuthHint::Auto,
        };

        report.hosts.push(ImportedHost {
            name,
            host,
            port,
            username,
            group,
            tags,
            jump_host,
            proxy_command: None,
            proxy: None,
            auth,
            forward_agent,
            forward_x11: false,
            startup_command: None,
            notes,
            source_format: ImportSourceFormat::TermiusCsv,
        });
    }

    Ok(report)
}

fn build_group_map(root: &Value) -> HashMap<String, String> {
    let Some(groups) = root.get("groups").and_then(Value::as_array) else {
        return HashMap::new();
    };
    let mut raw: HashMap<String, (String, Option<String>)> = HashMap::new();
    for g in groups {
        let Some(id) = json_str(g, &["id", "uuid"]) else {
            continue;
        };
        let Some(label) = json_str(g, &["label", "name"]) else {
            continue;
        };
        let parent = json_str(g, &["parent_id", "parent"]).map(ToString::to_string);
        raw.insert(id.to_string(), (label.to_string(), parent));
    }

    let mut resolved = HashMap::new();
    for id in raw.keys() {
        let mut chain = Vec::new();
        let mut cursor = Some(id.as_str());
        let mut depth = 0usize;
        while let Some(curr) = cursor {
            if depth >= 16 {
                break;
            }
            depth += 1;
            if let Some((label, parent)) = raw.get(curr) {
                chain.push(label.clone());
                cursor = parent.as_deref();
            } else {
                break;
            }
        }
        chain.reverse();
        resolved.insert(id.clone(), chain.join("/"));
    }
    resolved
}

fn build_key_map(root: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for field in ["ssh_keys", "keys", "identities"] {
        if let Some(arr) = root.get(field).and_then(Value::as_array) {
            for k in arr {
                if let Some(id) = json_str(k, &["id", "uuid"])
                    && let Some(label) = json_str(k, &["label", "name"])
                {
                    map.insert(id.to_string(), label.to_string());
                }
            }
        }
    }
    map
}

fn resolve_termius_group(item: &Value, group_paths: &HashMap<String, String>) -> Option<String> {
    if let Some(gid) = json_str(item, &["group_id"]) {
        return group_paths
            .get(gid)
            .cloned()
            .or_else(|| clean_opt_str(Some(gid)));
    }
    if let Some(g) = json_str(item, &["group", "groups"]) {
        return group_paths
            .get(g)
            .cloned()
            .or_else(|| clean_opt_str(Some(g)));
    }
    if let Some(arr) = item.get("groups").and_then(Value::as_array) {
        let names: Vec<String> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|s| group_paths.get(s).cloned().unwrap_or_else(|| s.to_string()))
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !names.is_empty() {
            return Some(names.join("/"));
        }
    }
    None
}

fn parse_json_tags(item: &Value) -> Vec<String> {
    if let Some(arr) = item.get("tags").and_then(Value::as_array) {
        return arr
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .or_else(|| v.get("name").and_then(Value::as_str))
                    .or_else(|| v.get("label").and_then(Value::as_str))
            })
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect();
    }
    if let Some(s) = item.get("tags").and_then(Value::as_str) {
        return s
            .split([',', ';'])
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(ToString::to_string)
            .collect();
    }
    Vec::new()
}

fn resolve_termius_jump(item: &Value, host_id_map: &HashMap<String, String>) -> Option<String> {
    if let Some(direct) = clean_opt_str(json_str(item, &["jump_host", "proxy_jump"])) {
        return Some(host_id_map.get(&direct).cloned().unwrap_or(direct));
    }
    if let Some(chain) = item.get("chain").and_then(Value::as_array) {
        let hops: Vec<String> = chain
            .iter()
            .filter_map(|v| {
                v.as_str()
                    .or_else(|| v.get("host_id").and_then(Value::as_str))
                    .or_else(|| v.get("address").and_then(Value::as_str))
            })
            .map(|h| host_id_map.get(h).cloned().unwrap_or_else(|| h.to_string()))
            .filter(|s| !s.trim().is_empty())
            .collect();
        if !hops.is_empty() {
            return Some(hops.join(","));
        }
    }
    None
}

fn resolve_termius_auth(
    obj: &serde_json::Map<String, Value>,
    key_names: &HashMap<String, String>,
    forward_agent: bool,
) -> ImportedAuthHint {
    for field in ["identity_file", "private_key_path", "key_path"] {
        if let Some(p) = obj.get(field).and_then(Value::as_str).map(str::trim)
            && !p.is_empty()
        {
            return ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from(p)),
                key_name: None,
                passphrase_protected: false,
            };
        }
    }
    for field in ["ssh_key", "key_id", "identity", "key_name"] {
        if let Some(raw) = obj.get(field).and_then(Value::as_str).map(str::trim)
            && !raw.is_empty()
        {
            let resolved = key_names
                .get(raw)
                .cloned()
                .unwrap_or_else(|| raw.to_string());
            let is_path =
                resolved.contains('/') || resolved.contains('\\') || resolved.starts_with('~');
            return ImportedAuthHint::PrivateKey {
                path: is_path.then(|| PathBuf::from(&resolved)),
                key_name: (!is_path).then_some(resolved),
                passphrase_protected: false,
            };
        }
    }
    if obj
        .get("password")
        .and_then(Value::as_str)
        .is_some_and(|p| !p.is_empty())
        || obj
            .get("auth_method")
            .and_then(Value::as_str)
            .is_some_and(|m| m.eq_ignore_ascii_case("password"))
    {
        return ImportedAuthHint::Password;
    }
    if forward_agent {
        ImportedAuthHint::Agent
    } else {
        ImportedAuthHint::Auto
    }
}

fn json_str<'a>(val: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for &k in keys {
        if let Some(s) = val.get(k).and_then(Value::as_str) {
            return Some(s);
        }
    }
    None
}

fn json_port(val: &Value, keys: &[&str]) -> Option<u16> {
    for &k in keys {
        if let Some(v) = val.get(k) {
            if let Some(n) = v.as_u64()
                && n > 0
                && let Ok(p) = u16::try_from(n)
            {
                return Some(p);
            }
            if let Some(s) = v.as_str()
                && let Ok(p) = s.trim().parse::<u16>()
                && p > 0
            {
                return Some(p);
            }
        }
    }
    None
}

fn json_bool(val: &Value, keys: &[&str]) -> Option<bool> {
    for &k in keys {
        if let Some(v) = val.get(k) {
            if let Some(b) = v.as_bool() {
                return Some(b);
            }
            if let Some(s) = v.as_str() {
                match s.trim().to_ascii_lowercase().as_str() {
                    "true" | "yes" | "1" => return Some(true),
                    "false" | "no" | "0" => return Some(false),
                    _ => {}
                }
            }
        }
    }
    None
}

/// Minimal RFC 4180 CSV parser supporting quoted fields, embedded commas/newlines, and `""` escapes.
fn parse_csv_rows(input: &str) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else {
            match ch {
                '"' if field.is_empty() => in_quotes = true,
                ',' => {
                    row.push(std::mem::take(&mut field));
                }
                '\r' => {
                    if chars.peek() == Some(&'\n') {
                        chars.next();
                    }
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                '\n' => {
                    row.push(std::mem::take(&mut field));
                    rows.push(std::mem::take(&mut row));
                }
                other => field.push(other),
            }
        }
    }

    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_termius_json_with_nested_groups_keys_tags_and_jump_chain() {
        let json = r#"{
            "groups": [
                { "id": "g1", "label": "Production" },
                { "id": "g2", "label": "EU-West", "parent_id": "g1" }
            ],
            "ssh_keys": [
                { "id": "k1", "label": "prod-ed25519" }
            ],
            "hosts": [
                {
                    "id": "h-bastion",
                    "label": "eu-bastion",
                    "address": "bastion.eu.example.com",
                    "port": 22,
                    "username": "jump",
                    "group_id": "g2",
                    "agent_forwarding": true
                },
                {
                    "id": "h-app",
                    "label": "app-01",
                    "address": "10.20.0.15",
                    "port": 2222,
                    "username": "deploy",
                    "group_id": "g2",
                    "tags": ["prod", "api"],
                    "ssh_key": "k1",
                    "chain": ["h-bastion"],
                    "notes": "Main API box"
                },
                {
                    "id": "h-telnet",
                    "label": "switch",
                    "address": "10.20.0.254",
                    "protocol": "telnet"
                }
            ]
        }"#;

        let report = import_termius_json(json).unwrap();
        assert_eq!(report.format, Some(ImportSourceFormat::TermiusJson));
        assert_eq!(report.hosts.len(), 2);
        assert_eq!(report.skipped, 1);
        assert_eq!(report.warnings.len(), 1);

        let app = &report.hosts[1];
        assert_eq!(app.name, "app-01");
        assert_eq!(app.host, "10.20.0.15");
        assert_eq!(app.port, 2222);
        assert_eq!(app.username.as_deref(), Some("deploy"));
        assert_eq!(app.group.as_deref(), Some("Production/EU-West"));
        assert_eq!(app.tags, vec!["prod", "api"]);
        assert_eq!(app.jump_host.as_deref(), Some("eu-bastion"));
        assert_eq!(
            app.auth,
            ImportedAuthHint::PrivateKey {
                path: None,
                key_name: Some("prod-ed25519".into()),
                passphrase_protected: false,
            }
        );
        assert_eq!(app.notes.as_deref(), Some("Main API box"));
    }

    #[test]
    fn imports_termius_csv_with_quotes_tags_and_protocol_filter() {
        let csv = "\
Groups,Label,Tags,Hostname/IP,Port,Username,Protocol,SSH Key,Jump Host,Notes
Prod/DB,\"Primary, DB\",\"db,postgres\",10.0.5.10,5432,postgres,ssh,~/.ssh/id_db,bastion,\"Quoted \"\"note\"\"\"
Lab,Router,net,192.168.1.1,23,admin,telnet,,,
";
        let report = import_termius_csv(csv).unwrap();
        assert_eq!(report.format, Some(ImportSourceFormat::TermiusCsv));
        assert_eq!(report.hosts.len(), 1);
        assert_eq!(report.skipped, 1);

        let db = &report.hosts[0];
        assert_eq!(db.name, "Primary, DB");
        assert_eq!(db.host, "10.0.5.10");
        assert_eq!(db.port, 5432);
        assert_eq!(db.username.as_deref(), Some("postgres"));
        assert_eq!(db.group.as_deref(), Some("Prod/DB"));
        assert_eq!(db.tags, vec!["db", "postgres"]);
        assert_eq!(db.jump_host.as_deref(), Some("bastion"));
        assert_eq!(db.notes.as_deref(), Some("Quoted \"note\""));
        assert_eq!(
            db.auth,
            ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from("~/.ssh/id_db")),
                key_name: None,
                passphrase_protected: false,
            }
        );
    }
}
