//! MobaXterm `.mxtsessions` INI session bookmark importer.

use crate::importers::{
    ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost,
};
use std::path::PathBuf;

/// Imports SSH sessions from a MobaXterm `.mxtsessions` INI export string.
pub fn import_mobaxterm(content: &str) -> ImportReport {
    let cleaned = content.trim_start_matches('\u{feff}');
    let mut report = ImportReport::new(ImportSourceFormat::MobaXterm);

    let mut current_group: Option<String> = None;
    let mut in_bookmarks_section = false;

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(sec) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_bookmarks_section = sec.to_ascii_lowercase().starts_with("bookmarks");
            current_group = None;
            continue;
        }
        if !in_bookmarks_section {
            continue;
        }

        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key_trimmed = key.trim();
        let val_trimmed = val.trim();

        if key_trimmed.eq_ignore_ascii_case("SubRep") {
            let norm = val_trimmed.replace('\\', "/").trim_matches('/').to_string();
            current_group = (!norm.is_empty()).then_some(norm);
            continue;
        }
        if key_trimmed.eq_ignore_ascii_case("ImgNum") {
            continue;
        }

        // Session value format: `#<icon_id>#<proto>%<host>%<port>%<user>%...#<terminal_opts>#<comment>`
        if !val_trimmed.starts_with('#') {
            continue;
        }
        let segments: Vec<&str> = val_trimmed.split('#').collect();
        // segments[0] = "", segments[1] = icon_id, segments[2] = `%`-delimited connection fields
        let Some(conn_spec) = segments.get(2) else {
            report.skipped += 1;
            continue;
        };
        let fields: Vec<&str> = conn_spec.split('%').collect();
        let proto = fields.first().copied().unwrap_or("");
        if proto != "0" {
            // 0 = SSH in MobaXterm; other codes are Telnet (1), RDP (4), VNC (5), FTP (7), etc.
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                Some(key_trimmed.to_string()),
                format!("skipped non-SSH MobaXterm protocol code '{proto}'"),
            ));
            continue;
        }

        let host = fields.get(1).map_or("", |s| s.trim());
        if host.is_empty() {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                Some(key_trimmed.to_string()),
                "MobaXterm SSH bookmark missing host",
            ));
            continue;
        }
        let port = fields
            .get(2)
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(22);
        let username = fields
            .get(3)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        // Field 5: X11 forwarding (`-1` enabled, `0` disabled).
        let forward_x11 = fields.get(5).is_some_and(|v| v.trim() == "-1");

        // Fields 7..=9: optional SSH gateway / jump host (`host`, `port`, `user`).
        let jump_host = build_mobaxterm_jump(
            fields.get(7).copied().unwrap_or(""),
            fields.get(8).copied().unwrap_or(""),
            fields.get(9).copied().unwrap_or(""),
        );

        // Field 13 (`-1` or `1` = use private key) & Field 14 (private key file path).
        let key_path = fields
            .get(14)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != "0" && *s != "-1")
            .map(PathBuf::from);
        let auth = match key_path {
            Some(path) => ImportedAuthHint::PrivateKey {
                path: Some(path),
                key_name: None,
                passphrase_protected: false,
            },
            None => ImportedAuthHint::Auto,
        };

        // Field 16 or 15 sometimes stores startup command or agent forwarding (`-1`).
        let forward_agent = fields.get(15).is_some_and(|v| v.trim() == "-1");
        let startup_command = fields
            .get(10)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && *s != "0" && *s != "-1")
            .map(ToString::to_string);

        // Trailing `#` segment (`#<icon>#<conn>#<font>#<color>#<lock>#<comment>`) may contain session comment.
        let notes = segments
            .get(6)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        report.hosts.push(ImportedHost {
            name: key_trimmed.to_string(),
            host: host.to_string(),
            port,
            username,
            group: current_group.clone(),
            tags: Vec::new(),
            jump_host,
            proxy_command: None,
            proxy: None,
            auth,
            forward_agent,
            forward_x11,
            startup_command,
            notes,
            source_format: ImportSourceFormat::MobaXterm,
        });
    }

    report
}

fn build_mobaxterm_jump(raw_host: &str, raw_port: &str, raw_user: &str) -> Option<String> {
    let host = raw_host.trim();
    if host.is_empty() {
        return None;
    }
    let user = raw_user.trim();
    let port = raw_port
        .trim()
        .parse::<u16>()
        .ok()
        .filter(|&p| p > 0 && p != 22);
    let mut out = String::new();
    if !user.is_empty() {
        out.push_str(user);
        out.push('@');
    }
    out.push_str(host);
    if let Some(p) = port {
        out.push(':');
        out.push_str(&p.to_string());
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_mobaxterm_mxtsessions_with_subrep_jump_key_and_x11() {
        let raw = r"
[Bookmarks]
SubRep=
ImgNum=42
Bastion=#109#0%bastion.example.com%22%ops%%-1%-1%%%%%0%0%0%%%-1%0%0%0##0#

[Bookmarks_1]
SubRep=Production\Web
ImgNum=41
Web-01=#109#0%10.0.1.25%2222%deploy%%-1%-1%bastion.example.com%2200%jump%%0%0%1%C:\Users\dev\.ssh\id_prod%-1%0#MobaFont%10#0#0#Primary web node
Win-RDP=#91#4%10.0.1.99%3389%Administrator%#MobaFont%10#0#0#
";

        let report = import_mobaxterm(raw);
        assert_eq!(report.format, Some(ImportSourceFormat::MobaXterm));
        assert_eq!(report.hosts.len(), 2);
        assert_eq!(report.skipped, 1);

        let bastion = &report.hosts[0];
        assert_eq!(bastion.name, "Bastion");
        assert_eq!(bastion.host, "bastion.example.com");
        assert_eq!(bastion.port, 22);
        assert_eq!(bastion.username.as_deref(), Some("ops"));
        assert_eq!(bastion.group, None);
        assert!(bastion.forward_x11);

        let web = &report.hosts[1];
        assert_eq!(web.name, "Web-01");
        assert_eq!(web.host, "10.0.1.25");
        assert_eq!(web.port, 2222);
        assert_eq!(web.username.as_deref(), Some("deploy"));
        assert_eq!(web.group.as_deref(), Some("Production/Web"));
        assert_eq!(
            web.jump_host.as_deref(),
            Some("jump@bastion.example.com:2200")
        );
        assert!(web.forward_x11);
        assert!(web.forward_agent);
        assert_eq!(
            web.auth,
            ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from(r"C:\Users\dev\.ssh\id_prod")),
                key_name: None,
                passphrase_protected: false,
            }
        );
        assert_eq!(web.notes.as_deref(), Some("Primary web node"));
    }
}
