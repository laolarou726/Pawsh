//! Xshell `.xsh` INI single-file and directory-tree importer (UTF-8 and UTF-16 LE/BE).

use crate::importers::{
    ImportError, ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost,
    clean_opt_str, decode_text_with_bom,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Imports a single Xshell `.xsh` INI text document.
pub fn import_xshell_str(
    content: &str,
    fallback_name: Option<&str>,
    group: Option<String>,
) -> ImportReport {
    let cleaned = content.trim_start_matches('\u{feff}');
    let sections = parse_ini_sections(cleaned);
    let mut report = ImportReport::new(ImportSourceFormat::Xshell);

    let conn = sections.get("connection");
    let auth_sec = sections.get("connection:authentication");
    let ssh_sec = sections.get("connection:ssh");
    let proxy_sec = sections.get("connection:proxy");

    let proto = conn
        .and_then(|s| s.get("protocol"))
        .map_or("SSH", String::as_str);
    if !proto.eq_ignore_ascii_case("ssh") && !proto.eq_ignore_ascii_case("sftp") {
        report.skipped += 1;
        report.warnings.push(ImportWarning::new(
            fallback_name.map(ToString::to_string),
            format!("skipped non-SSH Xshell protocol '{proto}'"),
        ));
        return report;
    }

    let Some(host) = clean_opt_str(conn.and_then(|s| s.get("host")).map(String::as_str)) else {
        report.skipped += 1;
        report.warnings.push(ImportWarning::new(
            fallback_name.map(ToString::to_string),
            "Xshell .xsh file missing [CONNECTION] Host",
        ));
        return report;
    };

    let name = clean_opt_str(fallback_name).unwrap_or_else(|| host.clone());
    let port = conn
        .and_then(|s| s.get("port"))
        .and_then(|p| p.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
        .unwrap_or(22);
    let notes = clean_opt_str(conn.and_then(|s| s.get("description")).map(String::as_str));

    let username = clean_opt_str(auth_sec.and_then(|s| s.get("username")).map(String::as_str));
    let forward_agent = parse_ini_bool(
        ssh_sec
            .and_then(|s| s.get("forwardagent"))
            .or_else(|| auth_sec.and_then(|s| s.get("useagent"))),
    )
    .unwrap_or(false);
    let forward_x11 = parse_ini_bool(ssh_sec.and_then(|s| s.get("forwardx11")).or_else(|| {
        sections
            .get("connection:ssh:tunneling")
            .and_then(|s| s.get("forwardx11"))
    }))
    .unwrap_or(false);

    let jump_host = clean_opt_str(
        proxy_sec
            .and_then(|s| s.get("proxy"))
            .or_else(|| ssh_sec.and_then(|s| s.get("jumphost")))
            .map(String::as_str),
    );
    let startup_command = clean_opt_str(
        sections
            .get("connection:ssh")
            .and_then(|s| s.get("command"))
            .map(String::as_str),
    );

    let user_key = clean_opt_str(auth_sec.and_then(|s| s.get("userkey")).map(String::as_str));
    let method = auth_sec
        .and_then(|s| s.get("method"))
        .map(|s| s.trim().to_ascii_lowercase());
    let auth = match method.as_deref() {
        Some("publickey" | "public key") => {
            let (path, key_name) = match user_key {
                Some(k) if k.contains('/') || k.contains('\\') || k.starts_with('~') => {
                    (Some(PathBuf::from(k)), None)
                }
                Some(k) => (None, Some(k)),
                None => (None, None),
            };
            ImportedAuthHint::PrivateKey {
                path,
                key_name,
                passphrase_protected: false,
            }
        }
        Some("password") => ImportedAuthHint::Password,
        Some("keyboardinteractive" | "keyboard interactive") => {
            ImportedAuthHint::KeyboardInteractive
        }
        _ if user_key.is_some() => {
            let k = user_key.unwrap_or_default();
            let is_path = k.contains('/') || k.contains('\\') || k.starts_with('~');
            ImportedAuthHint::PrivateKey {
                path: is_path.then(|| PathBuf::from(&k)),
                key_name: (!is_path).then_some(k),
                passphrase_protected: false,
            }
        }
        _ if forward_agent => ImportedAuthHint::Agent,
        _ => ImportedAuthHint::Auto,
    };

    report.hosts.push(ImportedHost {
        name,
        host,
        port,
        username,
        group,
        tags: Vec::new(),
        jump_host,
        proxy_command: None,
        proxy: None,
        auth,
        forward_agent,
        forward_x11,
        startup_command,
        notes,
        source_format: ImportSourceFormat::Xshell,
    });

    report
}

/// Recursively imports all `.xsh` files from an Xshell Sessions directory, mapping subdirectory
/// paths into normalized `group` hierarchies.
pub fn import_xshell_dir(root_dir: &Path) -> Result<ImportReport, ImportError> {
    let mut report = ImportReport::new(ImportSourceFormat::Xshell);
    let mut stack: Vec<(PathBuf, Option<String>)> = vec![(root_dir.to_path_buf(), None)];

    while let Some((dir, group)) = stack.pop() {
        let entries = std::fs::read_dir(&dir).map_err(|source| ImportError::Io {
            path: dir.clone(),
            source,
        })?;

        let mut children: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).collect();
        children.sort();

        for path in children {
            if path.is_dir() {
                let dir_name = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default()
                    .trim();
                let next_group = match (&group, dir_name.is_empty()) {
                    (_, true) => group.clone(),
                    (Some(parent), false) => Some(format!("{parent}/{dir_name}")),
                    (None, false) => Some(dir_name.to_string()),
                };
                stack.push((path, next_group));
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("xsh"))
            {
                let bytes = match std::fs::read(&path) {
                    Ok(b) => b,
                    Err(err) => {
                        report.skipped += 1;
                        report.warnings.push(ImportWarning::new(
                            Some(path.display().to_string()),
                            format!("failed to read .xsh file: {err}"),
                        ));
                        continue;
                    }
                };
                let decoded = decode_text_with_bom(&bytes);
                let stem = path.file_stem().and_then(|s| s.to_str());
                let sub = import_xshell_str(&decoded, stem, group.clone());
                report.hosts.extend(sub.hosts);
                report.skipped += sub.skipped;
                report.warnings.extend(sub.warnings);
            }
        }
    }

    Ok(report)
}

fn parse_ini_sections(input: &str) -> HashMap<String, HashMap<String, String>> {
    let mut sections: HashMap<String, HashMap<String, String>> = HashMap::new();
    let mut current_sec = String::new();

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            current_sec = sec.trim().to_ascii_lowercase();
            sections.entry(current_sec.clone()).or_default();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            sections
                .entry(current_sec.clone())
                .or_default()
                .insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }

    sections
}

fn parse_ini_bool(raw: Option<&String>) -> Option<bool> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn imports_xshell_directory_with_utf16_and_nested_groups() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root =
            std::env::temp_dir().join(format!("pawsh-xshell-{}-{nanos}", std::process::id()));
        let sub = root.join("Prod").join("Tokyo");
        std::fs::create_dir_all(&sub).unwrap();

        let xsh_utf8 = "\
[CONNECTION]
Protocol=SSH
Host=10.88.0.10
Port=2222
Description=Tokyo app node

[CONNECTION:AUTHENTICATION]
UserName=ops
Method=PublicKey
UserKey=prod-tokyo-key

[CONNECTION:SSH]
ForwardAgent=1
ForwardX11=1
";
        std::fs::write(sub.join("app-01.xsh"), xsh_utf8).unwrap();

        // Also test a UTF-16 LE BOM `.xsh` file (real Windows Xshell default encoding).
        let xsh_utf16_src = "\
[CONNECTION]
Protocol=SSH
Host=10.88.0.20
Port=22
[CONNECTION:AUTHENTICATION]
UserName=admin
Method=Password
";
        let mut utf16_bytes = vec![0xFFu8, 0xFE];
        for unit in xsh_utf16_src.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::write(root.join("bastion.xsh"), utf16_bytes).unwrap();

        let report = import_xshell_dir(&root).unwrap();
        assert_eq!(report.format, Some(ImportSourceFormat::Xshell));
        assert_eq!(report.hosts.len(), 2);

        let app = report.hosts.iter().find(|h| h.name == "app-01").unwrap();
        assert_eq!(app.host, "10.88.0.10");
        assert_eq!(app.port, 2222);
        assert_eq!(app.username.as_deref(), Some("ops"));
        assert_eq!(app.group.as_deref(), Some("Prod/Tokyo"));
        assert!(app.forward_agent);
        assert!(app.forward_x11);
        assert_eq!(app.notes.as_deref(), Some("Tokyo app node"));
        assert_eq!(
            app.auth,
            ImportedAuthHint::PrivateKey {
                path: None,
                key_name: Some("prod-tokyo-key".into()),
                passphrase_protected: false,
            }
        );

        let bastion = report.hosts.iter().find(|h| h.name == "bastion").unwrap();
        assert_eq!(bastion.host, "10.88.0.20");
        assert_eq!(bastion.username.as_deref(), Some("admin"));
        assert_eq!(bastion.auth, ImportedAuthHint::Password);
        assert_eq!(bastion.group, None);

        let _ = std::fs::remove_dir_all(&root);
    }
}
