//! PuTTY `.reg` Windows registry export parser (cross-platform, UTF-8 & UTF-16) and native
//! Windows registry reader (`HKCU\Software\SimonTatham\PuTTY\Sessions`).

#[cfg(windows)]
use crate::importers::ImportError;
use crate::importers::{
    ImportReport, ImportSourceFormat, ImportWarning, ImportedAuthHint, ImportedHost, clean_opt_str,
    decode_text_with_bom,
};
use crate::types::{ProxyConfig, ProxyKind};
use std::collections::HashMap;
use std::path::PathBuf;

const PUTTY_SESSIONS_MARKER: &str = r"software\simontatham\putty\sessions\";

/// Imports PuTTY SSH sessions from raw `.reg` file bytes (handles UTF-16 LE/BE BOM produced by
/// `regedit.exe` as well as UTF-8).
pub fn import_putty_reg_bytes(bytes: &[u8]) -> ImportReport {
    let text = decode_text_with_bom(bytes);
    import_putty_reg_str(&text)
}

/// Imports PuTTY SSH sessions from a decoded `.reg` Windows Registry Editor text export.
pub fn import_putty_reg_str(content: &str) -> ImportReport {
    let cleaned = content.trim_start_matches('\u{feff}');
    let mut sessions: Vec<(String, HashMap<String, RegValue>)> = Vec::new();
    let mut current: Option<(String, HashMap<String, RegValue>)> = None;

    for raw_line in cleaned.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(key_path) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            if let Some(prev) = current.take() {
                sessions.push(prev);
            }
            let lower = key_path.to_ascii_lowercase();
            if let Some(pos) = lower.find(PUTTY_SESSIONS_MARKER) {
                let raw_name = &key_path[pos + PUTTY_SESSIONS_MARKER.len()..];
                if !raw_name.is_empty() && !raw_name.contains('\\') {
                    let decoded_name = percent_decode(raw_name);
                    current = Some((decoded_name, HashMap::new()));
                }
            }
            continue;
        }

        let Some((_, ref mut map)) = current else {
            continue;
        };
        if let Some((name, val)) = parse_reg_assignment(line) {
            map.insert(name.to_ascii_lowercase(), val);
        }
    }
    if let Some(prev) = current {
        sessions.push(prev);
    }

    let mut report = ImportReport::new(ImportSourceFormat::PuttyReg);
    populate_putty_report(&mut report, sessions, ImportSourceFormat::PuttyReg);
    report
}

/// Reads PuTTY sessions directly from the live Windows Registry
/// (`HKCU\Software\SimonTatham\PuTTY\Sessions`) using `reg.exe query` (pure-Rust, zero FFI).
#[cfg(windows)]
pub fn import_putty_from_windows_registry() -> Result<ImportReport, ImportError> {
    use std::process::Command;

    let output = Command::new("reg")
        .args(["query", r"HKCU\Software\SimonTatham\PuTTY\Sessions", "/s"])
        .output()
        .map_err(|source| ImportError::Io {
            path: PathBuf::from(r"HKCU\Software\SimonTatham\PuTTY\Sessions"),
            source,
        })?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.to_ascii_lowercase().contains("unable to find") {
            return Ok(ImportReport::new(ImportSourceFormat::PuttyRegistry));
        }
        return Err(ImportError::Parse {
            format: ImportSourceFormat::PuttyRegistry.display_name(),
            message: stderr.trim().to_string(),
        });
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let sessions = parse_reg_query_output(&stdout);
    let mut report = ImportReport::new(ImportSourceFormat::PuttyRegistry);
    populate_putty_report(&mut report, sessions, ImportSourceFormat::PuttyRegistry);
    Ok(report)
}

#[derive(Clone, Debug)]
enum RegValue {
    Str(String),
    Dword(u32),
}

impl RegValue {
    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            Self::Dword(_) => None,
        }
    }

    fn as_u32(&self) -> Option<u32> {
        match self {
            Self::Dword(n) => Some(*n),
            Self::Str(s) => s.trim().parse::<u32>().ok(),
        }
    }
}

fn populate_putty_report(
    report: &mut ImportReport,
    sessions: Vec<(String, HashMap<String, RegValue>)>,
    format: ImportSourceFormat,
) {
    for (session_name, map) in sessions {
        if session_name.eq_ignore_ascii_case("Default Settings") {
            report.skipped += 1;
            continue;
        }

        let protocol = map
            .get("protocol")
            .and_then(RegValue::as_str)
            .unwrap_or("ssh");
        if !protocol.eq_ignore_ascii_case("ssh") {
            report.skipped += 1;
            report.warnings.push(ImportWarning::new(
                Some(session_name),
                format!("skipped non-SSH PuTTY protocol '{protocol}'"),
            ));
            continue;
        }

        let Some(raw_host) = clean_opt_str(map.get("hostname").and_then(RegValue::as_str)) else {
            report.skipped += 1;
            continue;
        };

        // PuTTY allows `user@host` inside HostName as well as a separate UserName field.
        let (inline_user, host) = match raw_host.split_once('@') {
            Some((u, h)) if !u.trim().is_empty() && !h.trim().is_empty() => {
                (Some(u.trim().to_string()), h.trim().to_string())
            }
            _ => (None, raw_host),
        };

        let username =
            clean_opt_str(map.get("username").and_then(RegValue::as_str)).or(inline_user);
        let port = map
            .get("portnumber")
            .and_then(RegValue::as_u32)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p > 0)
            .unwrap_or(22);

        let forward_agent = map
            .get("agentfwd")
            .and_then(RegValue::as_u32)
            .is_some_and(|v| v != 0);
        let forward_x11 = map
            .get("x11forward")
            .and_then(RegValue::as_u32)
            .is_some_and(|v| v != 0);
        let startup_command = clean_opt_str(map.get("remotecommand").and_then(RegValue::as_str));

        let key_file = clean_opt_str(map.get("publickeyfile").and_then(RegValue::as_str));
        let auth = match key_file {
            Some(path) => ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from(path)),
                key_name: None,
                passphrase_protected: false,
            },
            None if forward_agent => ImportedAuthHint::Agent,
            None => ImportedAuthHint::Auto,
        };

        // ProxyMethod: 0=None, 1=HTTP, 2=SOCKS4, 3=SOCKS5, 4=Telnet, 5=Local (ProxyCommand), 6=SSH Jump
        let proxy_method = map
            .get("proxymethod")
            .and_then(RegValue::as_u32)
            .unwrap_or(0);
        let proxy_host = clean_opt_str(map.get("proxyhost").and_then(RegValue::as_str));
        let proxy_port = map
            .get("proxyport")
            .and_then(RegValue::as_u32)
            .and_then(|p| u16::try_from(p).ok())
            .filter(|&p| p > 0);
        let proxy_user = clean_opt_str(map.get("proxyusername").and_then(RegValue::as_str));

        let mut proxy = None;
        let mut proxy_command = None;
        let mut jump_host = None;

        match proxy_method {
            1 => {
                if let Some(ph) = proxy_host {
                    proxy = Some(ProxyConfig {
                        kind: ProxyKind::HttpConnect,
                        host: ph,
                        port: proxy_port.unwrap_or(8080),
                        auth_required: proxy_user.is_some(),
                        username: proxy_user,
                    });
                }
            }
            3 => {
                if let Some(ph) = proxy_host {
                    proxy = Some(ProxyConfig {
                        kind: ProxyKind::Socks5,
                        host: ph,
                        port: proxy_port.unwrap_or(1080),
                        auth_required: proxy_user.is_some(),
                        username: proxy_user,
                    });
                }
            }
            5 => {
                if let Some(cmd) =
                    clean_opt_str(map.get("proxytelnetcommand").and_then(RegValue::as_str))
                {
                    // Translate PuTTY's `%host`/`%port`/`%user` tokens to OpenSSH `%h`/`%p`/`%r`.
                    proxy_command = Some(
                        cmd.replace("%host", "%h")
                            .replace("%port", "%p")
                            .replace("%user", "%r"),
                    );
                }
            }
            6 => {
                if let Some(jh) = proxy_host {
                    let mut spec = String::new();
                    if let Some(u) = proxy_user {
                        spec.push_str(&u);
                        spec.push('@');
                    }
                    spec.push_str(&jh);
                    if let Some(p) = proxy_port.filter(|&p| p != 22) {
                        spec.push(':');
                        spec.push_str(&p.to_string());
                    }
                    jump_host = Some(spec);
                }
            }
            _ => {}
        }

        report.hosts.push(ImportedHost {
            name: session_name,
            host,
            port,
            username,
            group: None,
            tags: Vec::new(),
            jump_host,
            proxy_command,
            proxy,
            auth,
            forward_agent,
            forward_x11,
            startup_command,
            notes: None,
            source_format: format,
        });
    }
}

fn parse_reg_assignment(line: &str) -> Option<(String, RegValue)> {
    let rest = line.strip_prefix('"')?;
    let mut name = String::new();
    let mut eq_start = None;
    let mut escaped = false;
    for (idx, ch) in rest.char_indices() {
        if escaped {
            name.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == '"' {
            eq_start = Some(idx + 1);
            break;
        }
        name.push(ch);
    }
    let after_name = &rest[eq_start?..];
    let val_raw = after_name.trim_start().strip_prefix('=')?.trim();

    if let Some(hex) = val_raw.strip_prefix("dword:") {
        let num = u32::from_str_radix(hex.trim(), 16).ok()?;
        return Some((name, RegValue::Dword(num)));
    }
    if val_raw.starts_with('"') && val_raw.ends_with('"') && val_raw.len() >= 2 {
        let inner = &val_raw[1..val_raw.len() - 1];
        return Some((name, RegValue::Str(unescape_reg_string(inner))));
    }
    None
}

fn unescape_reg_string(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex_str, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Parses `reg.exe query HKCU\Software\SimonTatham\PuTTY\Sessions /s` stdout into session maps.
#[cfg_attr(
    not(windows),
    allow(
        dead_code,
        reason = "Windows registry output parser is only called at runtime on Windows and in unit tests"
    )
)]
fn parse_reg_query_output(output: &str) -> Vec<(String, HashMap<String, RegValue>)> {
    let mut sessions: Vec<(String, HashMap<String, RegValue>)> = Vec::new();
    let mut current: Option<(String, HashMap<String, RegValue>)> = None;

    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !raw_line.starts_with(' ') && !raw_line.starts_with('\t') {
            if let Some(prev) = current.take() {
                sessions.push(prev);
            }
            let lower = trimmed.to_ascii_lowercase();
            if let Some(pos) = lower.find(PUTTY_SESSIONS_MARKER) {
                let raw_name = &trimmed[pos + PUTTY_SESSIONS_MARKER.len()..];
                if !raw_name.is_empty() && !raw_name.contains('\\') {
                    current = Some((percent_decode(raw_name), HashMap::new()));
                }
            }
            continue;
        }

        let Some((_, ref mut map)) = current else {
            continue;
        };
        // Format: `    ValueName    REG_SZ    value data...`
        let mut parts = trimmed.splitn(3, "    ");
        let name = parts.next().map_or("", str::trim);
        let kind = parts.next().map_or("", str::trim);
        let data = parts.next().map_or("", str::trim);
        if name.is_empty() || kind.is_empty() {
            continue;
        }
        if kind.eq_ignore_ascii_case("REG_SZ") {
            map.insert(name.to_ascii_lowercase(), RegValue::Str(data.to_string()));
        } else if kind.eq_ignore_ascii_case("REG_DWORD") {
            let parsed =
                if let Some(hex) = data.strip_prefix("0x").or_else(|| data.strip_prefix("0X")) {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    data.parse::<u32>().ok()
                };
            if let Some(n) = parsed {
                map.insert(name.to_ascii_lowercase(), RegValue::Dword(n));
            }
        }
    }

    if let Some(prev) = current {
        sessions.push(prev);
    }
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_putty_reg_with_url_decoding_dwords_proxies_and_utf16() {
        let reg = r#"Windows Registry Editor Version 5.00

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Default%20Settings]
"HostName"=""
"PortNumber"=dword:00000016
"Protocol"="ssh"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\Prod%20API%20%28EU%29]
"HostName"="deploy@10.50.0.12"
"PortNumber"=dword:000008ae
"Protocol"="ssh"
"PublicKeyFile"="C:\\Users\\dev\\.ssh\\prod.ppk"
"AgentFwd"=dword:00000001
"X11Forward"=dword:00000001
"ProxyMethod"=dword:00000003
"ProxyHost"="127.0.0.1"
"ProxyPort"=dword:00000438
"ProxyUsername"="proxyu"
"RemoteCommand"="tmux new -A -s main"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\SSM%20Box]
"HostName"="i-0abcdef12345"
"UserName"="ec2-user"
"PortNumber"=dword:00000016
"Protocol"="ssh"
"ProxyMethod"=dword:00000005
"ProxyTelnetCommand"="aws ssm start-session --target %host --parameters portNumber=%port"

[HKEY_CURRENT_USER\Software\SimonTatham\PuTTY\Sessions\COM3]
"HostName"="COM3"
"Protocol"="serial"
"#;

        // Verify UTF-16 LE BOM roundtrip just like Windows `regedit.exe /e`.
        let mut utf16_bytes = vec![0xFFu8, 0xFE];
        for unit in reg.encode_utf16() {
            utf16_bytes.extend_from_slice(&unit.to_le_bytes());
        }

        let report = import_putty_reg_bytes(&utf16_bytes);
        assert_eq!(report.format, Some(ImportSourceFormat::PuttyReg));
        assert_eq!(report.hosts.len(), 2);
        assert_eq!(report.skipped, 2); // Default Settings + serial COM3

        let api = &report.hosts[0];
        assert_eq!(api.name, "Prod API (EU)");
        assert_eq!(api.host, "10.50.0.12");
        assert_eq!(api.port, 2222); // 0x08ae
        assert_eq!(api.username.as_deref(), Some("deploy"));
        assert!(api.forward_agent);
        assert!(api.forward_x11);
        assert_eq!(api.startup_command.as_deref(), Some("tmux new -A -s main"));
        assert_eq!(
            api.auth,
            ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from(r"C:\Users\dev\.ssh\prod.ppk")),
                key_name: None,
                passphrase_protected: false,
            }
        );
        assert_eq!(
            api.proxy,
            Some(ProxyConfig {
                kind: ProxyKind::Socks5,
                host: "127.0.0.1".into(),
                port: 1080, // 0x438
                username: Some("proxyu".into()),
                auth_required: true,
            })
        );

        let ssm = &report.hosts[1];
        assert_eq!(ssm.name, "SSM Box");
        assert_eq!(ssm.host, "i-0abcdef12345");
        assert_eq!(ssm.username.as_deref(), Some("ec2-user"));
        assert_eq!(
            ssm.proxy_command.as_deref(),
            Some("aws ssm start-session --target %h --parameters portNumber=%p")
        );
    }

    #[test]
    fn parses_reg_query_stdout_format() {
        let sample = "\
HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Lab%20Server
    HostName    REG_SZ    192.168.10.42
    PortNumber    REG_DWORD    0x16
    UserName    REG_SZ    ubuntu
    Protocol    REG_SZ    ssh
    AgentFwd    REG_DWORD    0x1
";
        let sessions = parse_reg_query_output(sample);
        let mut report = ImportReport::new(ImportSourceFormat::PuttyRegistry);
        populate_putty_report(&mut report, sessions, ImportSourceFormat::PuttyRegistry);
        assert_eq!(report.hosts.len(), 1);
        assert_eq!(report.hosts[0].name, "Lab Server");
        assert_eq!(report.hosts[0].host, "192.168.10.42");
        assert_eq!(report.hosts[0].port, 22);
        assert_eq!(report.hosts[0].username.as_deref(), Some("ubuntu"));
        assert!(report.hosts[0].forward_agent);
    }
}
