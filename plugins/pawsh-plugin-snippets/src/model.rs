//! Data model, hierarchical folder CRUD, curated starter snippets, and TOML persistence
//! for `pawsh.snippets`.

use pawsh_plugin_api::SnippetSummary;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub const DEFAULT_DRAWER_WIDTH_PX: f32 = 328.0;
pub const MIN_DRAWER_WIDTH_PX: f32 = 240.0;
pub const MAX_DRAWER_WIDTH_PX: f32 = 520.0;

/// Optional shell dialect hint attached to a snippet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellHint {
    #[default]
    Any,
    Posix,
    Bash,
    Zsh,
    Fish,
    PowerShell,
    Cmd,
}

impl ShellHint {
    pub const ALL: [Self; 7] = [
        Self::Any,
        Self::Posix,
        Self::Bash,
        Self::Zsh,
        Self::Fish,
        Self::PowerShell,
        Self::Cmd,
    ];

    pub const fn key(self) -> crate::i18n::SnippetsKey {
        match self {
            Self::Any => crate::i18n::SnippetsKey::ShellAny,
            Self::Posix => crate::i18n::SnippetsKey::ShellPosix,
            Self::Bash => crate::i18n::SnippetsKey::ShellBash,
            Self::Zsh => crate::i18n::SnippetsKey::ShellZsh,
            Self::Fish => crate::i18n::SnippetsKey::ShellFish,
            Self::PowerShell => crate::i18n::SnippetsKey::ShellPowerShell,
            Self::Cmd => crate::i18n::SnippetsKey::ShellCmd,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::Posix => "sh",
            Self::Bash => "bash",
            Self::Zsh => "zsh",
            Self::Fish => "fish",
            Self::PowerShell => "pwsh",
            Self::Cmd => "cmd",
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Any)
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&s| s == self).unwrap_or(0)
    }
}

/// Optional operating system hint attached to a snippet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OsHint {
    #[default]
    Any,
    Linux,
    MacOs,
    Windows,
}

impl OsHint {
    pub const ALL: [Self; 4] = [Self::Any, Self::Linux, Self::MacOs, Self::Windows];

    pub const fn key(self) -> crate::i18n::SnippetsKey {
        match self {
            Self::Any => crate::i18n::SnippetsKey::OsAny,
            Self::Linux => crate::i18n::SnippetsKey::OsLinux,
            Self::MacOs => crate::i18n::SnippetsKey::OsMacOs,
            Self::Windows => crate::i18n::SnippetsKey::OsWindows,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Any => "Any",
            Self::Linux => "Linux",
            Self::MacOs => "macOS",
            Self::Windows => "Win",
        }
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Any)
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&o| o == self).unwrap_or(0)
    }
}

/// Explicit snippet dispatch execution mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExecutionMode {
    /// Insert rendered command text into the active terminal prompt without a trailing newline.
    Insert,
    /// Execute immediately in the active terminal by appending `\r`.
    #[default]
    Execute,
    /// Execute simultaneously across all active/selected broadcast terminal panes.
    BroadcastExecute,
    /// Execute across a saved SSH host group with pre-flight safety confirmation & summary panel.
    HostGroup,
}

impl ExecutionMode {
    pub const ALL: [Self; 4] = [
        Self::Insert,
        Self::Execute,
        Self::BroadcastExecute,
        Self::HostGroup,
    ];

    pub const fn key(self) -> crate::i18n::SnippetsKey {
        match self {
            Self::Insert => crate::i18n::SnippetsKey::ModeInsert,
            Self::Execute => crate::i18n::SnippetsKey::ModeExecute,
            Self::BroadcastExecute => crate::i18n::SnippetsKey::ModeBroadcast,
            Self::HostGroup => crate::i18n::SnippetsKey::ModeHostGroup,
        }
    }

    pub const fn i18n_key(self) -> &'static str {
        self.key().key()
    }

    pub fn from_index(idx: usize) -> Self {
        Self::ALL.get(idx).copied().unwrap_or(Self::Execute)
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|&m| m == self).unwrap_or(1)
    }
}

/// Normalizes a hierarchical folder path (`" /Docker//Logs\\App/ "` -> `Some("Docker/Logs/App")`).
pub fn normalize_folder_path(raw: &str) -> Option<String> {
    let parts: Vec<&str> = raw
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

/// Returns the parent folder path if `path` is nested (`"Docker/Logs"` -> `Some("Docker")`).
pub fn parent_folder_path(path: &str) -> Option<String> {
    let normalized = normalize_folder_path(path)?;
    normalized
        .rfind('/')
        .map(|idx| normalized[..idx].to_string())
}

/// Returns the leaf display name of a folder path (`"Docker/Logs"` -> `"Logs"`).
pub fn folder_leaf_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Returns all ancestor paths including `path` itself (`"A/B/C"` -> `["A", "A/B", "A/B/C"]`).
pub fn folder_ancestors(path: &str) -> Vec<String> {
    let Some(norm) = normalize_folder_path(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut acc = String::new();
    for seg in norm.split('/') {
        if !acc.is_empty() {
            acc.push('/');
        }
        acc.push_str(seg);
        out.push(acc.clone());
    }
    out
}

/// Returns `true` if `candidate` equals `prefix` or is a descendant (`"prefix/..."`).
pub fn is_same_or_descendant_folder(candidate: &str, prefix: &str) -> bool {
    candidate == prefix
        || (candidate.len() > prefix.len()
            && candidate.starts_with(prefix)
            && candidate.as_bytes().get(prefix.len()) == Some(&b'/'))
}

/// Flattened hierarchical folder node for tree UI rendering.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderTreeRow {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub direct_count: usize,
    pub total_count: usize,
    pub has_children: bool,
}

/// A reusable parameterized command snippet entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnippetEntry {
    pub id: String,
    pub title: String,
    pub command: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub favorite: bool,
    #[serde(default)]
    pub shell_hint: ShellHint,
    #[serde(default)]
    pub os_hint: OsHint,
    #[serde(default)]
    pub auto_execute: bool,
    /// Persisted custom default values for interactive template placeholders.
    #[serde(default)]
    pub param_defaults: BTreeMap<String, String>,
    /// Execution counter used for ranking frequently used snippets higher.
    #[serde(default)]
    pub use_count: u64,
}

impl Default for SnippetEntry {
    fn default() -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            title: String::new(),
            command: String::new(),
            description: String::new(),
            folder: None,
            tags: Vec::new(),
            favorite: false,
            shell_hint: ShellHint::Any,
            os_hint: OsHint::Any,
            auto_execute: false,
            param_defaults: BTreeMap::new(),
            use_count: 0,
        }
    }
}

impl SnippetEntry {
    /// Converts this entry into the Layer-1 [`SnippetSummary`] contract consumed by Command Palette.
    pub fn to_summary(&self) -> SnippetSummary {
        SnippetSummary {
            id: self.id.clone(),
            title: self.title.clone(),
            command: self.command.clone(),
            description: self.description.clone(),
            tags: self.tags.clone(),
            folder: self.folder.clone(),
            auto_execute: self.auto_execute,
        }
    }

    /// Normalizes whitespace in title, folder path, and deduplicated tags.
    pub fn normalized(mut self) -> Self {
        if self.id.trim().is_empty() {
            self.id = Uuid::new_v4().to_string();
        }
        self.title = self.title.trim().to_string();
        self.description = self.description.trim().to_string();
        self.folder = self.folder.as_deref().and_then(normalize_folder_path);
        let mut seen = BTreeSet::new();
        self.tags = self
            .tags
            .into_iter()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty() && seen.insert(t.to_ascii_lowercase()))
            .collect();
        self
    }
}

/// Parses a comma-separated tag list into trimmed, deduplicated tags.
pub fn parse_tags_csv(raw: &str) -> Vec<String> {
    let mut seen = BTreeSet::new();
    raw.split([',', ';'])
        .map(str::trim)
        .filter(|t| !t.is_empty() && seen.insert(t.to_ascii_lowercase()))
        .map(ToString::to_string)
        .collect()
}

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.snippets"]`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnippetsConfig {
    pub drawer_open: bool,
    pub drawer_width_px: f32,
    pub folders: Vec<String>,
    pub snippets: Vec<SnippetEntry>,
}

impl Default for SnippetsConfig {
    fn default() -> Self {
        Self::with_starter_snippets()
    }
}

impl SnippetsConfig {
    /// Creates an empty library (useful for clean unit tests).
    pub fn empty() -> Self {
        Self {
            drawer_open: false,
            drawer_width_px: DEFAULT_DRAWER_WIDTH_PX,
            folders: Vec::new(),
            snippets: Vec::new(),
        }
    }

    /// Curated starter snippets demonstrating built-in variables, interactive parameters,
    /// folders, tags, and favorites.
    pub fn with_starter_snippets() -> Self {
        let mut cfg = Self::empty();
        cfg.folders = vec![
            "System".to_string(),
            "Docker".to_string(),
            "Docker/Logs".to_string(),
            "Git".to_string(),
            "Kubernetes".to_string(),
        ];
        cfg.snippets = vec![
            SnippetEntry {
                id: "builtin.docker.tail_logs".to_string(),
                title: "Tail Docker Container Logs".to_string(),
                command: "docker logs -f --tail {{lines:100}} {{container|Container name|app}}"
                    .to_string(),
                description: "Stream recent container logs with customizable tail depth"
                    .to_string(),
                folder: Some("Docker/Logs".to_string()),
                tags: vec!["docker".to_string(), "logs".to_string()],
                favorite: true,
                shell_hint: ShellHint::Any,
                os_hint: OsHint::Any,
                auto_execute: true,
                param_defaults: BTreeMap::new(),
                use_count: 0,
            },
            SnippetEntry {
                id: "builtin.git.compact_log".to_string(),
                title: "Git Graph Log".to_string(),
                command: "git log --oneline --graph --decorate -n {{count:20}}".to_string(),
                description: "Compact branch graph of recent commits".to_string(),
                folder: Some("Git".to_string()),
                tags: vec!["git".to_string(), "history".to_string()],
                favorite: true,
                shell_hint: ShellHint::Any,
                os_hint: OsHint::Any,
                auto_execute: true,
                param_defaults: BTreeMap::new(),
                use_count: 0,
            },
            SnippetEntry {
                id: "builtin.sys.context_banner".to_string(),
                title: "Print Session Context".to_string(),
                command: "echo \"[{{date}} {{time}}] {{user}}@{{host}} ({{session}}) in {{cwd}}\""
                    .to_string(),
                description: "Verify active host, user, working directory, and timestamp"
                    .to_string(),
                folder: Some("System".to_string()),
                tags: vec!["info".to_string(), "context".to_string()],
                favorite: false,
                shell_hint: ShellHint::Posix,
                os_hint: OsHint::Any,
                auto_execute: true,
                param_defaults: BTreeMap::new(),
                use_count: 0,
            },
            SnippetEntry {
                id: "builtin.sys.disk_usage".to_string(),
                title: "Top Directory Sizes".to_string(),
                command: "du -sh {{path:.}}/* | sort -hr | head -n {{limit:15}}".to_string(),
                description: "List largest entries inside a directory".to_string(),
                folder: Some("System".to_string()),
                tags: vec!["disk".to_string(), "storage".to_string()],
                favorite: false,
                shell_hint: ShellHint::Posix,
                os_hint: OsHint::Linux,
                auto_execute: false,
                param_defaults: BTreeMap::new(),
                use_count: 0,
            },
            SnippetEntry {
                id: "builtin.k8s.pods".to_string(),
                title: "Kubernetes Pods by Namespace".to_string(),
                command: "kubectl get pods -n {{namespace|Kubernetes namespace|default}} -o wide"
                    .to_string(),
                description: "Inspect pods and node placement in a namespace".to_string(),
                folder: Some("Kubernetes".to_string()),
                tags: vec!["k8s".to_string(), "kubectl".to_string()],
                favorite: false,
                shell_hint: ShellHint::Any,
                os_hint: OsHint::Any,
                auto_execute: true,
                param_defaults: BTreeMap::new(),
                use_count: 0,
            },
        ];
        cfg
    }

    pub fn from_toml(value: Option<&toml::Value>) -> Self {
        let Some(raw) = value else {
            return Self::default();
        };
        let mut parsed: Self = raw.clone().try_into().unwrap_or_default();
        parsed.normalize();
        parsed
    }

    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self).unwrap_or_else(|_| toml::Value::Table(toml::map::Map::new()))
    }

    /// Normalizes drawer width, folder paths, and snippet entries.
    pub fn normalize(&mut self) {
        if !self.drawer_width_px.is_finite() {
            self.drawer_width_px = DEFAULT_DRAWER_WIDTH_PX;
        }
        self.drawer_width_px = self
            .drawer_width_px
            .clamp(MIN_DRAWER_WIDTH_PX, MAX_DRAWER_WIDTH_PX);

        let mut folder_set = BTreeSet::new();
        for f in &self.folders {
            for anc in folder_ancestors(f) {
                folder_set.insert(anc);
            }
        }
        for s in &mut self.snippets {
            *s = std::mem::take(s).normalized();
            if let Some(folder) = &s.folder {
                for anc in folder_ancestors(folder) {
                    folder_set.insert(anc);
                }
            }
        }
        self.folders = folder_set.into_iter().collect();
    }

    /// Returns all unique normalized folder paths in lexicographic hierarchical order.
    pub fn all_folder_paths(&self) -> Vec<String> {
        let mut set = BTreeSet::new();
        for f in &self.folders {
            for anc in folder_ancestors(f) {
                set.insert(anc);
            }
        }
        for s in &self.snippets {
            if let Some(folder) = &s.folder {
                for anc in folder_ancestors(folder) {
                    set.insert(anc);
                }
            }
        }
        set.into_iter().collect()
    }

    /// Builds a flattened folder tree ordered hierarchically with direct & recursive counts.
    pub fn build_folder_tree(&self) -> Vec<FolderTreeRow> {
        let paths = self.all_folder_paths();
        paths
            .iter()
            .map(|path| {
                let depth = path.matches('/').count();
                let name = folder_leaf_name(path).to_string();
                let direct_count = self
                    .snippets
                    .iter()
                    .filter(|s| s.folder.as_deref() == Some(path.as_str()))
                    .count();
                let total_count = self
                    .snippets
                    .iter()
                    .filter(|s| {
                        s.folder
                            .as_deref()
                            .is_some_and(|f| is_same_or_descendant_folder(f, path))
                    })
                    .count();
                let has_children = paths
                    .iter()
                    .any(|other| other != path && is_same_or_descendant_folder(other, path));
                FolderTreeRow {
                    path: path.clone(),
                    name,
                    depth,
                    direct_count,
                    total_count,
                    has_children,
                }
            })
            .collect()
    }

    /// Creates a folder (and any missing parent ancestors).
    pub fn create_folder(&mut self, raw_path: &str) -> Result<String, String> {
        let Some(norm) = normalize_folder_path(raw_path) else {
            return Err("Folder path cannot be empty".to_string());
        };
        if self.folders.iter().any(|f| f == &norm) {
            return Err(format!("Folder '{norm}' already exists"));
        }
        for anc in folder_ancestors(&norm) {
            if !self.folders.contains(&anc) {
                self.folders.push(anc);
            }
        }
        self.folders.sort();
        Ok(norm)
    }

    /// Renames `old_path` (plus all descendant subfolders and contained snippets) to `new_path`.
    pub fn rename_folder(&mut self, old_path: &str, new_raw: &str) -> Result<String, String> {
        let Some(old_norm) = normalize_folder_path(old_path) else {
            return Err("Original folder path is invalid".to_string());
        };
        let Some(new_norm) = normalize_folder_path(new_raw) else {
            return Err("New folder path cannot be empty".to_string());
        };
        if old_norm == new_norm {
            return Ok(new_norm);
        }
        if is_same_or_descendant_folder(&new_norm, &old_norm) {
            return Err("Cannot move a folder inside itself".to_string());
        }
        if !self.all_folder_paths().iter().any(|p| p == &old_norm) {
            return Err(format!("Folder '{old_norm}' not found"));
        }

        let rewrite = |path: &str| -> String {
            if path == old_norm {
                new_norm.clone()
            } else if is_same_or_descendant_folder(path, &old_norm) {
                format!("{new_norm}{}", &path[old_norm.len()..])
            } else {
                path.to_string()
            }
        };

        let mut next_folders = BTreeSet::new();
        for f in &self.folders {
            let rewritten = rewrite(f);
            for anc in folder_ancestors(&rewritten) {
                next_folders.insert(anc);
            }
        }
        for anc in folder_ancestors(&new_norm) {
            next_folders.insert(anc);
        }
        self.folders = next_folders.into_iter().collect();

        for s in &mut self.snippets {
            if let Some(folder) = &s.folder
                && is_same_or_descendant_folder(folder, &old_norm)
            {
                s.folder = Some(rewrite(folder));
            }
        }
        Ok(new_norm)
    }

    /// Deletes `path` and its subfolders. When `delete_snippets` is `false`, contained snippets
    /// are safely moved up to the deleted folder's parent (or root `None`).
    pub fn delete_folder(&mut self, raw_path: &str, delete_snippets: bool) -> bool {
        let Some(norm) = normalize_folder_path(raw_path) else {
            return false;
        };
        let existed = self.all_folder_paths().iter().any(|p| p == &norm);
        if !existed {
            return false;
        }
        let parent = parent_folder_path(&norm);
        self.folders
            .retain(|f| !is_same_or_descendant_folder(f, &norm));
        if delete_snippets {
            self.snippets.retain(|s| {
                !s.folder
                    .as_deref()
                    .is_some_and(|f| is_same_or_descendant_folder(f, &norm))
            });
        } else {
            for s in &mut self.snippets {
                if s.folder
                    .as_deref()
                    .is_some_and(|f| is_same_or_descendant_folder(f, &norm))
                {
                    s.folder.clone_from(&parent);
                }
            }
        }
        true
    }

    /// Inserts or updates a snippet by `id`.
    pub fn upsert_snippet(&mut self, entry: SnippetEntry) -> String {
        let entry = entry.normalized();
        let id = entry.id.clone();
        if let Some(folder) = &entry.folder {
            for anc in folder_ancestors(folder) {
                if !self.folders.contains(&anc) {
                    self.folders.push(anc);
                }
            }
            self.folders.sort();
        }
        if let Some(existing) = self.snippets.iter_mut().find(|s| s.id == id) {
            *existing = entry;
        } else {
            self.snippets.push(entry);
        }
        id
    }

    pub fn delete_snippet(&mut self, id: &str) -> bool {
        let before = self.snippets.len();
        self.snippets.retain(|s| s.id != id);
        self.snippets.len() != before
    }

    pub fn toggle_favorite(&mut self, id: &str) -> bool {
        if let Some(s) = self.snippets.iter_mut().find(|s| s.id == id) {
            s.favorite = !s.favorite;
            true
        } else {
            false
        }
    }

    pub fn record_use(&mut self, id: &str) {
        if let Some(s) = self.snippets.iter_mut().find(|s| s.id == id) {
            s.use_count = s.use_count.saturating_add(1);
        }
    }

    pub fn update_param_defaults(&mut self, id: &str, defaults: &BTreeMap<String, String>) {
        if let Some(s) = self.snippets.iter_mut().find(|s| s.id == id) {
            for (k, v) in defaults {
                s.param_defaults.insert(k.clone(), v.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_crud_handles_nested_create_rename_and_safe_delete() {
        let mut cfg = SnippetsConfig::empty();
        assert_eq!(
            cfg.create_folder(" /Docker//Logs/ ").unwrap(),
            "Docker/Logs"
        );
        assert_eq!(cfg.folders, vec!["Docker", "Docker/Logs"]);
        cfg.create_folder("Docker/Logs").unwrap_err();

        cfg.upsert_snippet(SnippetEntry {
            id: "s1".to_string(),
            title: "Tail".to_string(),
            command: "docker logs -f app".to_string(),
            folder: Some("Docker/Logs".to_string()),
            ..SnippetEntry::default()
        });
        cfg.upsert_snippet(SnippetEntry {
            id: "s2".to_string(),
            title: "Inspect".to_string(),
            command: "docker inspect app".to_string(),
            folder: Some("Docker".to_string()),
            ..SnippetEntry::default()
        });

        // Cannot rename folder into its own descendant
        cfg.rename_folder("Docker", "Docker/Sub").unwrap_err();

        // Rename root folder cascades to nested folder and all contained snippets
        assert_eq!(
            cfg.rename_folder("Docker", "Containers").unwrap(),
            "Containers"
        );
        assert_eq!(cfg.folders, vec!["Containers", "Containers/Logs"]);
        assert_eq!(cfg.snippets[0].folder.as_deref(), Some("Containers/Logs"));
        assert_eq!(cfg.snippets[1].folder.as_deref(), Some("Containers"));

        let tree = cfg.build_folder_tree();
        assert_eq!(tree.len(), 2);
        assert_eq!(tree[0].path, "Containers");
        assert_eq!(tree[0].direct_count, 1);
        assert_eq!(tree[0].total_count, 2);
        assert!(tree[0].has_children);
        assert_eq!(tree[1].depth, 1);

        // Safe delete moves child snippets to parent folder
        assert!(cfg.delete_folder("Containers/Logs", false));
        assert_eq!(cfg.folders, vec!["Containers"]);
        assert_eq!(cfg.snippets[0].folder.as_deref(), Some("Containers"));

        // Destructive delete removes contained snippets
        assert!(cfg.delete_folder("Containers", true));
        assert_eq!(cfg.folders.len(), 0);
        assert_eq!(cfg.snippets.len(), 0);
    }

    #[test]
    fn toml_roundtrip_preserves_snippets_folders_and_param_defaults() {
        let mut cfg = SnippetsConfig::with_starter_snippets();
        cfg.drawer_open = true;
        cfg.snippets[0]
            .param_defaults
            .insert("container".to_string(), "nginx".to_string());
        let val = cfg.to_toml();
        let restored = SnippetsConfig::from_toml(Some(&val));
        assert!(restored.drawer_open);
        assert_eq!(restored.snippets.len(), cfg.snippets.len());
        assert_eq!(
            restored.snippets[0]
                .param_defaults
                .get("container")
                .map(String::as_str),
            Some("nginx")
        );
    }
}
