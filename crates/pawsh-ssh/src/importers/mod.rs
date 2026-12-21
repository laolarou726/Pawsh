//! Competitor SSH host importers with auto-detection and normalized [`ImportedHost`] /
//! [`ImportReport`] output ready for `pawsh-plugin-ssh`.
//!
//! Supported formats (all pure-Rust, zero extra crate dependencies):
//! - **Termius** (JSON & CSV exports)
//! - **Tabby** (`config.yaml` profile & group structure)
//! - **MobaXterm** (`.mxtsessions` INI format)
//! - **Xshell** (`.xsh` INI files & directory trees, UTF-8 / UTF-16)
//! - **PuTTY** (`.reg` Windows registry exports + native Windows registry query)
//! - **FinalShell** (`conn/*.json` connection files & directories)

pub mod finalshell;
pub mod mobaxterm;
pub mod putty;
pub mod tabby;
pub mod termius;
pub mod xshell;

use crate::types::{ProxyConfig, SshAuthMethod, SshProfile, SshProfileSource};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Supported competitor export/configuration formats.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportSourceFormat {
    TermiusJson,
    TermiusCsv,
    TabbyYaml,
    MobaXterm,
    Xshell,
    PuttyReg,
    PuttyRegistry,
    FinalShell,
}

impl ImportSourceFormat {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::TermiusJson => "Termius (JSON)",
            Self::TermiusCsv => "Termius (CSV)",
            Self::TabbyYaml => "Tabby (config.yaml)",
            Self::MobaXterm => "MobaXterm (.mxtsessions)",
            Self::Xshell => "Xshell (.xsh)",
            Self::PuttyReg => "PuTTY (.reg)",
            Self::PuttyRegistry => "PuTTY (Windows Registry)",
            Self::FinalShell => "FinalShell (JSON)",
        }
    }
}

/// Normalized authentication metadata imported from a competitor host entry.
///
/// Passwords are never persisted in plaintext; `Password` simply records the auth strategy so the
/// UI can prompt or store secrets securely in the OS credential store.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ImportedAuthHint {
    #[default]
    Auto,
    Agent,
    Password,
    PrivateKey {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<PathBuf>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key_name: Option<String>,
        #[serde(default)]
        passphrase_protected: bool,
    },
    KeyboardInteractive,
}

/// Normalized host record returned by all competitor importers prior to saving into [`SshProfile`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportedHost {
    pub name: String,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jump_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyConfig>,
    #[serde(default)]
    pub auth: ImportedAuthHint,
    #[serde(default)]
    pub forward_agent: bool,
    #[serde(default)]
    pub forward_x11: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub startup_command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    pub source_format: ImportSourceFormat,
}

impl ImportedHost {
    /// Converts this normalized imported entry into a ready-to-save [`SshProfile`].
    pub fn into_ssh_profile(self, default_username: &str) -> SshProfile {
        let username = self
            .username
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(default_username)
            .to_string();
        let name = if self.name.trim().is_empty() {
            self.host.clone()
        } else {
            self.name
        };

        let mut profile = SshProfile::new(name, self.host, username);
        profile.port = if self.port == 0 { 22 } else { self.port };
        profile.group = self.group;
        profile.tags = self.tags;
        profile.jump_host = self.jump_host;
        profile.proxy_command = self.proxy_command;
        profile.proxy = self.proxy;
        profile.forward_agent = self.forward_agent;
        profile.forward_x11 = self.forward_x11;
        profile.startup_command = self.startup_command;
        profile.notes = self.notes;
        profile.source = SshProfileSource::UserSaved;

        match self.auth {
            ImportedAuthHint::Auto => profile.auth = SshAuthMethod::Auto,
            ImportedAuthHint::Agent => profile.auth = SshAuthMethod::Agent,
            ImportedAuthHint::Password => profile.auth = SshAuthMethod::Password,
            ImportedAuthHint::KeyboardInteractive => {
                profile.auth = SshAuthMethod::KeyboardInteractive;
            }
            ImportedAuthHint::PrivateKey {
                path,
                passphrase_protected,
                ..
            } => {
                if let Some(p) = path {
                    profile.identity_file = Some(p.clone());
                    profile.identity_files = vec![p.clone()];
                    profile.auth = SshAuthMethod::PrivateKey {
                        path: p,
                        passphrase_protected,
                    };
                } else {
                    profile.auth = SshAuthMethod::Auto;
                }
            }
        }

        profile
    }
}

/// Non-fatal diagnostic emitted for skipped/partial entries during import.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportWarning {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<String>,
    pub message: String,
}

impl ImportWarning {
    pub fn new(entry: Option<String>, message: impl Into<String>) -> Self {
        Self {
            entry,
            message: message.into(),
        }
    }
}

/// Summary returned by every importer containing normalized hosts, skipped count, and warnings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportReport {
    pub format: Option<ImportSourceFormat>,
    pub hosts: Vec<ImportedHost>,
    pub skipped: usize,
    pub warnings: Vec<ImportWarning>,
}

impl ImportReport {
    pub fn new(format: ImportSourceFormat) -> Self {
        Self {
            format: Some(format),
            hosts: Vec::new(),
            skipped: 0,
            warnings: Vec::new(),
        }
    }

    /// Converts all imported hosts into ready-to-save [`SshProfile`]s.
    pub fn into_ssh_profiles(self, default_username: &str) -> Vec<SshProfile> {
        self.hosts
            .into_iter()
            .map(|h| h.into_ssh_profile(default_username))
            .collect()
    }
}

/// Errors returned while reading or parsing competitor export files.
#[derive(Debug, Error)]
pub enum ImportError {
    #[error("I/O error reading import source at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("could not auto-detect SSH import format")]
    UnknownFormat,
    #[error("failed to parse {format} import data: {message}")]
    Parse {
        format: &'static str,
        message: String,
    },
    #[error("unsupported import operation: {0}")]
    Unsupported(String),
}

/// Attempts to auto-detect the competitor import format from optional filename/extension and text.
pub fn detect_import_format(path: Option<&Path>, content: &str) -> Option<ImportSourceFormat> {
    if let Some(p) = path
        && let Some(ext) = p.extension().and_then(|e| e.to_str())
    {
        match ext.to_ascii_lowercase().as_str() {
            "mxtsessions" => return Some(ImportSourceFormat::MobaXterm),
            "xsh" => return Some(ImportSourceFormat::Xshell),
            "reg" => return Some(ImportSourceFormat::PuttyReg),
            "yaml" | "yml" => return Some(ImportSourceFormat::TabbyYaml),
            "csv" => return Some(ImportSourceFormat::TermiusCsv),
            "json" => {
                if looks_like_finalshell_json(content) {
                    return Some(ImportSourceFormat::FinalShell);
                }
                return Some(ImportSourceFormat::TermiusJson);
            }
            _ => {}
        }
    }

    let trimmed = content.trim_start_matches('\u{feff}').trim_start();
    if trimmed.is_empty() {
        return None;
    }

    if trimmed.starts_with("Windows Registry Editor Version")
        || trimmed.starts_with("REGEDIT4")
        || trimmed.contains(r"Software\SimonTatham\PuTTY\Sessions")
    {
        return Some(ImportSourceFormat::PuttyReg);
    }
    if trimmed.contains("[Bookmarks]") && trimmed.contains("SubRep=") {
        return Some(ImportSourceFormat::MobaXterm);
    }
    if trimmed.contains("[CONNECTION]")
        && (trimmed.contains("[CONNECTION:AUTHENTICATION]") || trimmed.contains("Protocol=SSH"))
    {
        return Some(ImportSourceFormat::Xshell);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if looks_like_finalshell_json(trimmed) {
            return Some(ImportSourceFormat::FinalShell);
        }
        return Some(ImportSourceFormat::TermiusJson);
    }
    if (trimmed.contains("profiles:") || trimmed.contains("version:"))
        && (trimmed.contains("type: ssh")
            || trimmed.contains("type: 'ssh'")
            || trimmed.contains("type: \"ssh\""))
    {
        return Some(ImportSourceFormat::TabbyYaml);
    }
    if termius::looks_like_termius_csv(trimmed) {
        return Some(ImportSourceFormat::TermiusCsv);
    }

    None
}

fn looks_like_finalshell_json(content: &str) -> bool {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(content) else {
        return false;
    };
    if let Some(obj) = val.as_object() {
        if obj.contains_key("hosts") || obj.contains_key("ssh_keys") {
            return false;
        }
        return obj.contains_key("user_name")
            || obj.contains_key("authentication_type")
            || obj.contains_key("secret_key_id")
            || (obj.contains_key("host") && obj.contains_key("port"));
    }
    if let Some(arr) = val.as_array()
        && let Some(first) = arr.first().and_then(|v| v.as_object())
    {
        return first.contains_key("user_name") || first.contains_key("authentication_type");
    }
    false
}

/// Imports SSH hosts from raw text using either an explicit format or auto-detection.
pub fn import_from_str(
    format: Option<ImportSourceFormat>,
    content: &str,
    filename_hint: Option<&Path>,
) -> Result<ImportReport, ImportError> {
    let resolved = format
        .or_else(|| detect_import_format(filename_hint, content))
        .ok_or(ImportError::UnknownFormat)?;

    match resolved {
        ImportSourceFormat::TermiusJson => termius::import_termius_json(content),
        ImportSourceFormat::TermiusCsv => termius::import_termius_csv(content),
        ImportSourceFormat::TabbyYaml => tabby::import_tabby_yaml(content),
        ImportSourceFormat::MobaXterm => Ok(mobaxterm::import_mobaxterm(content)),
        ImportSourceFormat::Xshell => {
            let fallback_name = filename_hint
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str());
            Ok(xshell::import_xshell_str(content, fallback_name, None))
        }
        ImportSourceFormat::PuttyReg => Ok(putty::import_putty_reg_str(content)),
        ImportSourceFormat::PuttyRegistry => Err(ImportError::Unsupported(
            "PuttyRegistry reads directly from the Windows Registry; use import_putty_from_windows_registry()"
                .to_string(),
        )),
        ImportSourceFormat::FinalShell => finalshell::import_finalshell_json_str(content, None),
    }
}

/// Imports SSH hosts from a file or directory path (auto-detecting directory formats such as
/// Xshell `.xsh` folders and FinalShell `conn/` folders).
pub fn import_from_path(
    path: &Path,
    format: Option<ImportSourceFormat>,
) -> Result<ImportReport, ImportError> {
    if path.is_dir() {
        return match format {
            Some(ImportSourceFormat::Xshell) => xshell::import_xshell_dir(path),
            Some(ImportSourceFormat::FinalShell) => finalshell::import_finalshell_dir(path),
            None => {
                // Auto-detect whether directory holds `.xsh` files or FinalShell `*.json` files.
                if dir_contains_extension(path, "xsh") {
                    xshell::import_xshell_dir(path)
                } else if dir_contains_extension(path, "json") {
                    finalshell::import_finalshell_dir(path)
                } else {
                    Err(ImportError::UnknownFormat)
                }
            }
            Some(other) => Err(ImportError::Unsupported(format!(
                "{} expects a file path, not a directory",
                other.display_name()
            ))),
        };
    }

    let raw_bytes = std::fs::read(path).map_err(|source| ImportError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let decoded = decode_text_with_bom(&raw_bytes);
    import_from_str(format, &decoded, Some(path))
}

/// Decodes UTF-8 (with optional BOM), UTF-16 LE (BOM `FF FE`), or UTF-16 BE (BOM `FE FF`) text.
///
/// Required for real-world Windows exports from `regedit.exe` (PuTTY `.reg`) and Xshell (`.xsh`).
pub(crate) fn decode_text_with_bom(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_be_bytes(*c))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let clean = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    String::from_utf8_lossy(clean).into_owned()
}

fn dir_contains_extension(dir: &Path, ext: &str) -> bool {
    let mut stack = vec![dir.to_path_buf()];
    let mut visited = 0usize;
    while let Some(curr) = stack.pop() {
        if visited > 256 {
            break;
        }
        visited += 1;
        let Ok(rd) = std::fs::read_dir(&curr) else {
            continue;
        };
        for entry in rd.filter_map(Result::ok) {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            {
                return true;
            }
        }
    }
    false
}

pub(crate) fn clean_opt_str(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_text_handles_utf8_and_utf16_le_be_boms() {
        let utf8 = b"\xEF\xBB\xBFhello";
        assert_eq!(decode_text_with_bom(utf8), "hello");

        let mut le = vec![0xFF, 0xFE];
        for u in "Host=10.0.0.1".encode_utf16() {
            le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_text_with_bom(&le), "Host=10.0.0.1");

        let mut be = vec![0xFE, 0xFF];
        for u in "REGEDIT4".encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(decode_text_with_bom(&be), "REGEDIT4");
    }

    #[test]
    fn imported_host_converts_cleanly_to_ssh_profile() {
        let host = ImportedHost {
            name: "prod-web".into(),
            host: "10.0.1.5".into(),
            port: 2222,
            username: Some("deploy".into()),
            group: Some("Prod/Web".into()),
            tags: vec!["aws".into(), "web".into()],
            jump_host: Some("bastion".into()),
            proxy_command: None,
            proxy: None,
            auth: ImportedAuthHint::PrivateKey {
                path: Some(PathBuf::from("~/.ssh/id_prod")),
                key_name: Some("prod".into()),
                passphrase_protected: true,
            },
            forward_agent: true,
            forward_x11: true,
            startup_command: Some("tmux attach".into()),
            notes: Some("Primary web node".into()),
            source_format: ImportSourceFormat::TermiusJson,
        };
        let profile = host.into_ssh_profile("fallback");
        assert_eq!(profile.name, "prod-web");
        assert_eq!(profile.host, "10.0.1.5");
        assert_eq!(profile.port, 2222);
        assert_eq!(profile.username, "deploy");
        assert_eq!(profile.group.as_deref(), Some("Prod/Web"));
        assert_eq!(profile.tags, vec!["aws", "web"]);
        assert_eq!(profile.jump_host.as_deref(), Some("bastion"));
        assert!(profile.forward_agent);
        assert!(profile.forward_x11);
        assert_eq!(
            profile.auth,
            SshAuthMethod::PrivateKey {
                path: PathBuf::from("~/.ssh/id_prod"),
                passphrase_protected: true,
            }
        );
    }

    #[test]
    fn auto_detects_and_imports_all_six_competitor_formats() {
        let termius_json =
            r#"{"hosts":[{"label":"t-json","address":"10.0.0.1","username":"ops"}]}"#;
        let termius_csv = "Label,Hostname,Port,Username\nt-csv,10.0.0.2,22,ops\n";
        let tabby_yaml =
            "profiles:\n  - type: ssh\n    name: t-tabby\n    options:\n      host: 10.0.0.3\n";
        let moba = "[Bookmarks]\nSubRep=\nMoba1=#109#0%10.0.0.4%22%ops%%\n";
        let xshell = "[CONNECTION]\nProtocol=SSH\nHost=10.0.0.5\nPort=22\n[CONNECTION:AUTHENTICATION]\nUserName=ops\n";
        let putty = "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\SimonTatham\\PuTTY\\Sessions\\Box]\n\"HostName\"=\"10.0.0.6\"\n\"Protocol\"=\"ssh\"\n";
        let finalshell = r#"{"name":"fs1","host":"10.0.0.7","port":22,"user_name":"ops","authentication_type":1}"#;

        for (raw, expected_fmt, expected_host) in [
            (termius_json, ImportSourceFormat::TermiusJson, "10.0.0.1"),
            (termius_csv, ImportSourceFormat::TermiusCsv, "10.0.0.2"),
            (tabby_yaml, ImportSourceFormat::TabbyYaml, "10.0.0.3"),
            (moba, ImportSourceFormat::MobaXterm, "10.0.0.4"),
            (xshell, ImportSourceFormat::Xshell, "10.0.0.5"),
            (putty, ImportSourceFormat::PuttyReg, "10.0.0.6"),
            (finalshell, ImportSourceFormat::FinalShell, "10.0.0.7"),
        ] {
            assert_eq!(detect_import_format(None, raw), Some(expected_fmt));
            let report = import_from_str(None, raw, None).unwrap();
            assert_eq!(report.format, Some(expected_fmt));
            assert_eq!(report.hosts.len(), 1);
            assert_eq!(report.hosts[0].host, expected_host);
        }
    }
}
