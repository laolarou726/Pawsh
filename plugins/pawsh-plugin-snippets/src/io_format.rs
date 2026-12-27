//! Pure-Rust JSON and YAML import/export with bounded file reading (4 MiB cap),
//! preview conflict detection, and Skip / Overwrite / Rename merge policies for `pawsh.snippets`.

use crate::model::{SnippetEntry, SnippetsConfig, normalize_folder_path};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read as _;
use std::path::Path;
use uuid::Uuid;

/// Strict maximum import file size (4 MiB) enforced before allocating/parsing untrusted files.
pub const MAX_IMPORT_BYTES: usize = 4 * 1024 * 1024;

/// Current interchange schema version for exported JSON & YAML snippet bundles.
pub const EXPORT_SCHEMA_VERSION: u32 = 1;

/// Supported snippet library interchange formats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnippetFileFormat {
    #[default]
    Yaml,
    Json,
}

impl SnippetFileFormat {
    pub const ALL: [Self; 2] = [Self::Yaml, Self::Json];

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Yaml => "yaml",
            Self::Json => "json",
        }
    }

    pub const fn suggested_filename(self) -> &'static str {
        match self {
            Self::Yaml => "pawsh-snippets.yaml",
            Self::Json => "pawsh-snippets.json",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Yaml => "YAML",
            Self::Json => "JSON",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::Yaml => 0,
            Self::Json => 1,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        if idx == 1 { Self::Json } else { Self::Yaml }
    }

    /// Detects format from path extension (`json` vs `yaml`/`yml`).
    pub fn from_path(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }
}

/// Which subset of snippets to include when exporting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ExportScope {
    #[default]
    All,
    CurrentView,
}

impl ExportScope {
    pub const ALL: [Self; 2] = [Self::All, Self::CurrentView];

    pub fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::CurrentView => 1,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        if idx == 1 {
            Self::CurrentView
        } else {
            Self::All
        }
    }
}

/// Strategy applied when an imported snippet collides with an existing snippet by ID or `(folder, title)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictResolution {
    #[default]
    Skip,
    Overwrite,
    Rename,
}

impl ConflictResolution {
    pub const ALL: [Self; 3] = [Self::Skip, Self::Overwrite, Self::Rename];

    pub fn index(self) -> usize {
        match self {
            Self::Skip => 0,
            Self::Overwrite => 1,
            Self::Rename => 2,
        }
    }

    pub fn from_index(idx: usize) -> Self {
        match idx {
            1 => Self::Overwrite,
            2 => Self::Rename,
            _ => Self::Skip,
        }
    }
}

/// Versioned snippet interchange bundle serialized to JSON or YAML.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnippetExportBundle {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub snippets: Vec<SnippetEntry>,
}

const fn default_schema_version() -> u32 {
    EXPORT_SCHEMA_VERSION
}

impl SnippetExportBundle {
    pub fn from_entries(folders: Vec<String>, snippets: Vec<SnippetEntry>) -> Self {
        Self {
            schema_version: EXPORT_SCHEMA_VERSION,
            folders,
            snippets,
        }
    }
}

/// Structured error surfaced to the user on import or export failures.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SnippetIoError {
    FileTooLarge { actual_bytes: u64, max_bytes: usize },
    InvalidUtf8(String),
    UnsupportedSchemaVersion(u32),
    MalformedJson(String),
    MalformedYaml(String),
    EmptyImport,
    InvalidSnippet { index: usize, reason: String },
    IoError(String),
}

impl std::fmt::Display for SnippetIoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FileTooLarge {
                actual_bytes,
                max_bytes,
            } => write!(
                f,
                "Import file ({actual_bytes} bytes) exceeds maximum allowed size of {} MiB",
                max_bytes / (1024 * 1024)
            ),
            Self::InvalidUtf8(msg) => write!(f, "Import file is not valid UTF-8: {msg}"),
            Self::UnsupportedSchemaVersion(v) => {
                write!(f, "Unsupported snippet bundle schema version {v}")
            }
            Self::MalformedJson(msg) => write!(f, "Malformed JSON snippet file: {msg}"),
            Self::MalformedYaml(msg) => write!(f, "Malformed YAML snippet file: {msg}"),
            Self::EmptyImport => write!(f, "No snippets found in import file"),
            Self::InvalidSnippet { index, reason } => {
                write!(f, "Snippet #{} is invalid: {reason}", index + 1)
            }
            Self::IoError(msg) => write!(f, "File I/O error: {msg}"),
        }
    }
}

impl std::error::Error for SnippetIoError {}

/// Single detected conflict between an incoming snippet and an existing library entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportConflict {
    pub incoming_id: String,
    pub existing_id: String,
    pub title: String,
    pub folder: Option<String>,
}

/// Non-destructive preview computed before applying an import into [`SnippetsConfig`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportPreview {
    pub source_label: String,
    pub format: SnippetFileFormat,
    pub bundle: SnippetExportBundle,
    pub new_count: usize,
    pub conflicts: Vec<ImportConflict>,
    pub conflict_mode: ConflictResolution,
}

/// Outcome metrics returned after applying an import into [`SnippetsConfig`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImportSummary {
    pub added: usize,
    pub overwritten: usize,
    pub renamed: usize,
    pub skipped: usize,
    pub folders_added: usize,
}

/// Reads a file from disk with a strict [`MAX_IMPORT_BYTES`] cap (guards both metadata and read stream).
pub fn read_bounded_file(path: &Path) -> Result<Vec<u8>, SnippetIoError> {
    let meta = std::fs::metadata(path).map_err(|e| SnippetIoError::IoError(e.to_string()))?;
    if meta.len() > MAX_IMPORT_BYTES as u64 {
        return Err(SnippetIoError::FileTooLarge {
            actual_bytes: meta.len(),
            max_bytes: MAX_IMPORT_BYTES,
        });
    }
    let file = std::fs::File::open(path).map_err(|e| SnippetIoError::IoError(e.to_string()))?;
    let cap = usize::try_from(meta.len())
        .unwrap_or(MAX_IMPORT_BYTES)
        .min(MAX_IMPORT_BYTES);
    let mut buf = Vec::with_capacity(cap);
    let limit = (MAX_IMPORT_BYTES as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| SnippetIoError::IoError(e.to_string()))?;
    if buf.len() > MAX_IMPORT_BYTES {
        return Err(SnippetIoError::FileTooLarge {
            actual_bytes: buf.len() as u64,
            max_bytes: MAX_IMPORT_BYTES,
        });
    }
    Ok(buf)
}

/// Writes exported content atomically via `pawsh_core::fs::write_atomic`.
pub fn write_export_file(path: &Path, content: &str) -> Result<(), SnippetIoError> {
    pawsh_core::fs::atomic_write(path, content.as_bytes())
        .map_err(|e| SnippetIoError::IoError(e.to_string()))
}

/// Serializes `bundle` to pretty-printed JSON.
pub fn export_to_json(bundle: &SnippetExportBundle) -> Result<String, SnippetIoError> {
    serde_json::to_string_pretty(bundle).map_err(|e| SnippetIoError::MalformedJson(e.to_string()))
}

pub use crate::yaml_codec::export_to_yaml;

/// Serializes `bundle` in the chosen [`SnippetFileFormat`].
pub fn export_bundle(
    bundle: &SnippetExportBundle,
    format: SnippetFileFormat,
) -> Result<String, SnippetIoError> {
    match format {
        SnippetFileFormat::Json => export_to_json(bundle),
        SnippetFileFormat::Yaml => Ok(export_to_yaml(bundle)),
    }
}

/// Parses and validates raw UTF-8 JSON or YAML snippet import bytes (enforcing [`MAX_IMPORT_BYTES`]).
pub fn parse_import_bytes(
    bytes: &[u8],
    format_hint: Option<SnippetFileFormat>,
) -> Result<(SnippetFileFormat, SnippetExportBundle), SnippetIoError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(SnippetIoError::FileTooLarge {
            actual_bytes: bytes.len() as u64,
            max_bytes: MAX_IMPORT_BYTES,
        });
    }
    let text = std::str::from_utf8(bytes)
        .map_err(|e| SnippetIoError::InvalidUtf8(e.to_string()))?
        .trim_start_matches('\u{feff}');

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(SnippetIoError::EmptyImport);
    }

    let format = format_hint.unwrap_or_else(|| {
        if trimmed.starts_with('{') || trimmed.starts_with('[') {
            SnippetFileFormat::Json
        } else {
            SnippetFileFormat::Yaml
        }
    });

    let mut bundle = match format {
        SnippetFileFormat::Json => parse_json_bundle(trimmed)?,
        SnippetFileFormat::Yaml => crate::yaml_codec::parse_yaml_bundle(text)?,
    };

    validate_and_normalize_bundle(&mut bundle)?;
    Ok((format, bundle))
}

fn parse_json_bundle(text: &str) -> Result<SnippetExportBundle, SnippetIoError> {
    if text.starts_with('[') {
        let snippets: Vec<SnippetEntry> =
            serde_json::from_str(text).map_err(|e| SnippetIoError::MalformedJson(e.to_string()))?;
        return Ok(SnippetExportBundle {
            schema_version: EXPORT_SCHEMA_VERSION,
            folders: Vec::new(),
            snippets,
        });
    }
    serde_json::from_str::<SnippetExportBundle>(text)
        .map_err(|e| SnippetIoError::MalformedJson(e.to_string()))
}

fn validate_and_normalize_bundle(bundle: &mut SnippetExportBundle) -> Result<(), SnippetIoError> {
    if bundle.schema_version == 0 || bundle.schema_version > EXPORT_SCHEMA_VERSION {
        return Err(SnippetIoError::UnsupportedSchemaVersion(
            bundle.schema_version,
        ));
    }
    if bundle.snippets.is_empty() && bundle.folders.is_empty() {
        return Err(SnippetIoError::EmptyImport);
    }
    for (idx, snippet) in bundle.snippets.iter_mut().enumerate() {
        *snippet = std::mem::take(snippet).normalized();
        if snippet.title.is_empty() {
            return Err(SnippetIoError::InvalidSnippet {
                index: idx,
                reason: "missing title".to_string(),
            });
        }
        if snippet.command.trim().is_empty() {
            return Err(SnippetIoError::InvalidSnippet {
                index: idx,
                reason: "missing command".to_string(),
            });
        }
    }
    bundle.folders = bundle
        .folders
        .iter()
        .filter_map(|f| normalize_folder_path(f))
        .collect();
    Ok(())
}

/// Computes a non-destructive [`ImportPreview`] detailing new entries vs conflicts against `existing`.
pub fn preview_import(
    existing: &SnippetsConfig,
    bundle: SnippetExportBundle,
    source_label: impl Into<String>,
    format: SnippetFileFormat,
) -> ImportPreview {
    let mut conflicts = Vec::new();
    let mut new_count = 0usize;

    for incoming in &bundle.snippets {
        if let Some(matched) = find_conflicting_existing(existing, incoming) {
            conflicts.push(ImportConflict {
                incoming_id: incoming.id.clone(),
                existing_id: matched.id.clone(),
                title: incoming.title.clone(),
                folder: incoming.folder.clone(),
            });
        } else {
            new_count += 1;
        }
    }

    ImportPreview {
        source_label: source_label.into(),
        format,
        bundle,
        new_count,
        conflicts,
        conflict_mode: ConflictResolution::Skip,
    }
}

/// Applies `bundle` into `config` using `resolution` (`Skip`, `Overwrite`, or `Rename`).
pub fn apply_import(
    config: &mut SnippetsConfig,
    bundle: &SnippetExportBundle,
    resolution: ConflictResolution,
) -> ImportSummary {
    let mut summary = ImportSummary::default();
    let existing_folders: HashSet<String> = config.all_folder_paths().into_iter().collect();
    for folder in &bundle.folders {
        if let Some(norm) = normalize_folder_path(folder)
            && !existing_folders.contains(&norm)
            && config.create_folder(&norm).is_ok()
        {
            summary.folders_added += 1;
        }
    }

    for incoming in &bundle.snippets {
        let normalized = incoming.clone().normalized();
        let existing_idx = config.snippets.iter().position(|e| {
            e.id == normalized.id
                || (e.title.eq_ignore_ascii_case(&normalized.title)
                    && e.folder == normalized.folder)
        });

        match existing_idx {
            None => {
                config.upsert_snippet(normalized);
                summary.added += 1;
            }
            Some(idx) => match resolution {
                ConflictResolution::Skip => {
                    summary.skipped += 1;
                }
                ConflictResolution::Overwrite => {
                    let preserved_id = config.snippets[idx].id.clone();
                    let mut replacement = normalized;
                    replacement.id = preserved_id;
                    config.snippets[idx] = replacement;
                    summary.overwritten += 1;
                }
                ConflictResolution::Rename => {
                    let mut renamed = normalized;
                    renamed.id = Uuid::new_v4().to_string();
                    renamed.title = unique_renamed_title(
                        &config.snippets,
                        &renamed.title,
                        renamed.folder.as_deref(),
                    );
                    config.upsert_snippet(renamed);
                    summary.renamed += 1;
                }
            },
        }
    }

    config.normalize();
    summary
}

fn find_conflicting_existing<'a>(
    existing: &'a SnippetsConfig,
    incoming: &SnippetEntry,
) -> Option<&'a SnippetEntry> {
    existing.snippets.iter().find(|e| {
        e.id == incoming.id
            || (e.title.eq_ignore_ascii_case(&incoming.title) && e.folder == incoming.folder)
    })
}

fn unique_renamed_title(existing: &[SnippetEntry], base: &str, folder: Option<&str>) -> String {
    for n in 2usize..=10_000 {
        let candidate = format!("{base} ({n})");
        let taken = existing
            .iter()
            .any(|e| e.folder.as_deref() == folder && e.title.eq_ignore_ascii_case(&candidate));
        if !taken {
            return candidate;
        }
    }
    format!("{base} ({})", Uuid::new_v4().simple())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{OsHint, ShellHint};
    use std::collections::BTreeMap;

    fn sample_bundle() -> SnippetExportBundle {
        let mut defaults = BTreeMap::new();
        defaults.insert("env".to_string(), "staging".to_string());
        defaults.insert("tag".to_string(), "v1.12.0".to_string());
        SnippetExportBundle {
            schema_version: EXPORT_SCHEMA_VERSION,
            folders: vec!["Deploy".to_string(), "Deploy/K8s".to_string()],
            snippets: vec![
                SnippetEntry {
                    id: "snip-1".to_string(),
                    title: "Rollout: Cluster 部署".to_string(),
                    command: "kubectl -n {{env|choice:dev,staging,prod|staging}} set image deploy/api api=repo:{{tag:latest}}\nkubectl -n {{env}} rollout status deploy/api".to_string(),
                    description: "Deploy & verify rollout # with colon: and \"quotes\"".to_string(),
                    folder: Some("Deploy/K8s".to_string()),
                    tags: vec!["k8s".to_string(), "deploy".to_string()],
                    favorite: true,
                    shell_hint: ShellHint::Bash,
                    os_hint: OsHint::Linux,
                    auto_execute: false,
                    param_defaults: defaults,
                    use_count: 7,
                },
                SnippetEntry {
                    id: "snip-2".to_string(),
                    title: "Simple Echo".to_string(),
                    command: "echo 'hello: world'".to_string(),
                    description: String::new(),
                    folder: None,
                    tags: vec!["misc".to_string()],
                    favorite: false,
                    shell_hint: ShellHint::PowerShell,
                    os_hint: OsHint::MacOs,
                    auto_execute: true,
                    param_defaults: BTreeMap::new(),
                    use_count: 0,
                },
            ],
        }
    }

    #[test]
    fn json_and_yaml_roundtrip_preserve_multiline_unicode_and_param_defaults() {
        let bundle = sample_bundle();

        // JSON round-trip
        let json = export_to_json(&bundle).expect("export JSON");
        let (fmt_j, parsed_j) = parse_import_bytes(json.as_bytes(), None).expect("parse JSON");
        assert_eq!(fmt_j, SnippetFileFormat::Json);
        assert_eq!(parsed_j, bundle);

        // YAML round-trip
        let yaml = export_to_yaml(&bundle);
        let (fmt_y, parsed_y) = parse_import_bytes(yaml.as_bytes(), None).expect("parse YAML");
        assert_eq!(fmt_y, SnippetFileFormat::Yaml);
        assert_eq!(parsed_y, bundle);
    }

    #[test]
    fn yaml_parser_supports_flow_sequences_comments_doc_markers_and_bare_array() {
        let raw = r#"
---
# Bare snippet array in YAML
- id: arr-1
  title: 'Check Disk'
  command: "df -h {{path:/}}"
  tags: [disk, ops]
  favorite: true
  param_defaults: { path: "/var" }
...
"#;
        let (fmt, parsed) =
            parse_import_bytes(raw.as_bytes(), Some(SnippetFileFormat::Yaml)).expect("parse YAML");
        assert_eq!(fmt, SnippetFileFormat::Yaml);
        assert_eq!(parsed.snippets.len(), 1);
        assert_eq!(parsed.snippets[0].id, "arr-1");
        assert_eq!(parsed.snippets[0].tags, vec!["disk", "ops"]);
        assert_eq!(
            parsed.snippets[0]
                .param_defaults
                .get("path")
                .map(String::as_str),
            Some("/var")
        );
    }

    #[test]
    fn rejects_malformed_oversized_empty_and_unsupported_schema_imports() {
        // Oversized buffer > 4 MiB
        let big = vec![b' '; MAX_IMPORT_BYTES + 1];
        assert!(matches!(
            parse_import_bytes(&big, Some(SnippetFileFormat::Json)),
            Err(SnippetIoError::FileTooLarge { .. })
        ));

        // Oversized file on disk
        let tmp = std::env::temp_dir().join(format!(
            "pawsh-snip-oversized-{}.json",
            Uuid::new_v4().simple()
        ));
        std::fs::write(&tmp, vec![b'a'; MAX_IMPORT_BYTES + 16]).expect("write big temp file");
        let file_res = read_bounded_file(&tmp);
        let _ = std::fs::remove_file(&tmp);
        assert!(matches!(file_res, Err(SnippetIoError::FileTooLarge { .. })));

        // Malformed JSON
        assert!(matches!(
            parse_import_bytes(b"{not valid json", Some(SnippetFileFormat::Json)),
            Err(SnippetIoError::MalformedJson(_))
        ));

        // Malformed YAML (unterminated quote / tab indent)
        assert!(matches!(
            parse_import_bytes(
                b"snippets:\n  - title: \"unterminated\n",
                Some(SnippetFileFormat::Yaml)
            ),
            Err(SnippetIoError::MalformedYaml(_))
        ));
        assert!(matches!(
            parse_import_bytes(b"\tsnippets: []\n", Some(SnippetFileFormat::Yaml)),
            Err(SnippetIoError::MalformedYaml(_))
        ));

        // Unsupported schema version
        assert!(matches!(
            parse_import_bytes(
                br#"{"schema_version":99,"folders":[],"snippets":[]}"#,
                Some(SnippetFileFormat::Json)
            ),
            Err(SnippetIoError::UnsupportedSchemaVersion(99))
        ));

        // Missing command
        assert!(matches!(
            parse_import_bytes(
                br#"{"schema_version":1,"snippets":[{"id":"x","title":"No Cmd","command":"   "}]}"#,
                Some(SnippetFileFormat::Json)
            ),
            Err(SnippetIoError::InvalidSnippet { index: 0, .. })
        ));
    }

    #[test]
    fn conflict_modes_skip_overwrite_and_rename_work_accurately() {
        let mut base = SnippetsConfig::empty();
        base.upsert_snippet(SnippetEntry {
            id: "s1".to_string(),
            title: "Health Check".to_string(),
            command: "curl http://old".to_string(),
            folder: Some("Ops".to_string()),
            ..SnippetEntry::default()
        });

        let incoming = SnippetExportBundle {
            schema_version: 1,
            folders: vec!["Ops".to_string(), "NewFolder".to_string()],
            snippets: vec![
                SnippetEntry {
                    id: "s1".to_string(),
                    title: "Health Check".to_string(),
                    command: "curl http://new".to_string(),
                    folder: Some("Ops".to_string()),
                    ..SnippetEntry::default()
                },
                SnippetEntry {
                    id: "s2".to_string(),
                    title: "Uptime".to_string(),
                    command: "uptime".to_string(),
                    folder: Some("NewFolder".to_string()),
                    ..SnippetEntry::default()
                },
            ],
        };

        let preview = preview_import(&base, incoming.clone(), "ops.yaml", SnippetFileFormat::Yaml);
        assert_eq!(preview.new_count, 1);
        assert_eq!(preview.conflicts.len(), 1);
        assert_eq!(preview.conflicts[0].existing_id, "s1");

        // 1. Skip
        let mut cfg_skip = base.clone();
        let sum_skip = apply_import(&mut cfg_skip, &incoming, ConflictResolution::Skip);
        assert_eq!(sum_skip.added, 1);
        assert_eq!(sum_skip.skipped, 1);
        assert_eq!(cfg_skip.snippets.len(), 2);
        assert_eq!(cfg_skip.snippets[0].command, "curl http://old");

        // 2. Overwrite
        let mut cfg_over = base.clone();
        let sum_over = apply_import(&mut cfg_over, &incoming, ConflictResolution::Overwrite);
        assert_eq!(sum_over.added, 1);
        assert_eq!(sum_over.overwritten, 1);
        assert_eq!(cfg_over.snippets.len(), 2);
        assert_eq!(cfg_over.snippets[0].command, "curl http://new");

        // 3. Rename
        let mut cfg_ren = base;
        let sum_ren = apply_import(&mut cfg_ren, &incoming, ConflictResolution::Rename);
        assert_eq!(sum_ren.added, 1);
        assert_eq!(sum_ren.renamed, 1);
        assert_eq!(cfg_ren.snippets.len(), 3);
        assert!(
            cfg_ren
                .snippets
                .iter()
                .any(|s| s.title == "Health Check (2)" && s.command == "curl http://new")
        );
    }
}
