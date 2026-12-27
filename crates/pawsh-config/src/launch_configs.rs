//! Named launch configurations (`launch_configs.toml`), per-repository project workspaces
//! (`.pawsh/workspace.toml`), and SHA-256-pinned [`WorkspaceTrustStore`] (`workspace_trust.json`).
//!
//! Security invariants:
//! - `.pawsh/workspace.toml` parsing is strictly bounded to [`MAX_REPO_WORKSPACE_FILE_BYTES`]
//!   (256 KiB) via both metadata inspection and `Read::take(MAX + 1)`.
//! - Symlinks for `.pawsh` or `.pawsh/workspace.toml` that escape the canonical repository root
//!   are rejected with [`LaunchConfigError::SymlinkEscape`].
//! - Parsing NEVER executes startup commands or applies environment overrides.
//! - [`WorkspaceTrustStore`] persists atomically with `0o600` permissions on Unix and records both
//!   the canonical repository root and the exact SHA-256 digest of `.pawsh/workspace.toml`, so any
//!   post-trust modification (e.g. a malicious `git pull`) triggers [`WorkspaceTrustStatus::DigestChanged`]
//!   and forces re-approval before executing startup commands or env overrides.

use crate::recent_workspaces::normalize_workspace_folder_path;
use crate::store::{ConfigError, sha256_bytes};
pub use crate::workspace_trust::{
    MAX_TRUSTED_WORKSPACES, WORKSPACE_TRUST_FILENAME, WORKSPACE_TRUST_SCHEMA_VERSION,
    WorkspaceTrustEntry, WorkspaceTrustFile, WorkspaceTrustStatus, WorkspaceTrustStore,
};
use pawsh_core::{LayoutNode, SplitDirection};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// Current schema version for `<config_root>/launch_configs.toml`.
pub const LAUNCH_CONFIGS_SCHEMA_VERSION: u32 = 1;

/// File name of user-saved named launch configurations under `<config_root>`.
pub const LAUNCH_CONFIGS_FILENAME: &str = "launch_configs.toml";

/// Relative directory inside a repository holding project workspace definitions.
pub const REPO_WORKSPACE_DIR: &str = ".pawsh";

/// File name inside [`.pawsh`](REPO_WORKSPACE_DIR) describing project launch layouts.
pub const REPO_WORKSPACE_FILENAME: &str = "workspace.toml";

/// Strict upper bound on `.pawsh/workspace.toml` size (`256 KiB`).
pub const MAX_REPO_WORKSPACE_FILE_BYTES: u64 = 256 * 1024;

/// Maximum user-saved named launch configs persisted in `launch_configs.toml`.
pub const MAX_LAUNCH_CONFIGS: usize = 128;

/// Maximum tabs permitted inside a single [`LaunchConfig`].
pub const MAX_TABS_PER_LAUNCH_CONFIG: usize = 32;

/// Maximum leaf panes permitted inside a single [`LaunchTabSpec`].
pub const MAX_PANES_PER_TAB: usize = 16;

/// Maximum binary split tree nesting depth permitted inside a [`LaunchTabSpec`].
pub const MAX_SPLIT_TREE_DEPTH: usize = 8;

/// Maximum startup commands permitted per pane.
pub const MAX_STARTUP_COMMANDS_PER_PANE: usize = 32;

/// Maximum environment variable overrides permitted per pane.
pub const MAX_ENV_VARS_PER_PANE: usize = 64;

/// Maximum character length of a [`LaunchConfig`] name.
pub const MAX_LAUNCH_CONFIG_NAME_CHARS: usize = 80;

/// Maximum character length of a [`LaunchConfig`] description.
pub const MAX_LAUNCH_CONFIG_DESC_CHARS: usize = 240;

const fn default_launch_schema_version() -> u32 {
    LAUNCH_CONFIGS_SCHEMA_VERSION
}

const fn default_split_ratio() -> f32 {
    0.5
}

/// Validation and loading errors for launch configurations and `.pawsh/workspace.toml`.
#[derive(Debug, Error)]
pub enum LaunchConfigError {
    #[error("launch configuration name cannot be empty")]
    EmptyName,
    #[error("launch configuration name contains invalid control characters")]
    InvalidNameChars,
    #[error(
        "launch configuration name exceeds maximum length ({MAX_LAUNCH_CONFIG_NAME_CHARS} chars)"
    )]
    NameTooLong,
    #[error("launch configuration '{0}' must define at least one tab")]
    EmptyTabs(String),
    #[error(
        "workspace config '{path}' exceeds maximum allowed size ({actual_bytes} bytes > {MAX_REPO_WORKSPACE_FILE_BYTES} bytes)"
    )]
    FileTooLarge { path: PathBuf, actual_bytes: u64 },
    #[error(
        "workspace config path '{path}' resolves outside repository root '{repo_root}' (symlink escape rejected)"
    )]
    SymlinkEscape { path: PathBuf, repo_root: PathBuf },
    #[error("workspace config path '{path}' is not a regular file")]
    NotRegularFile { path: PathBuf },
    #[error("failed to read workspace config '{path}': {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("workspace config '{path}' is not valid UTF-8: {source}")]
    InvalidUtf8 {
        path: PathBuf,
        #[source]
        source: std::str::Utf8Error,
    },
    #[error("failed to parse workspace config '{path}': {source}")]
    InvalidToml {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
}

/// Sanitizes a single-line string by stripping NUL/control characters and collapsing CR/LF.
fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\0' && (!c.is_control() || c == ' '))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        trimmed.chars().take(max_chars).collect()
    }
}

/// Sanitizes a single startup command (strips NUL/CR/LF so one entry cannot smuggle extra lines).
fn sanitize_startup_command(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|&c| c != '\0' && c != '\r' && c != '\n')
        .collect();
    let trimmed = cleaned.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Formats a 32-byte SHA-256 digest as 64 lowercase hexadecimal characters.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = sha256_bytes(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        let _ = write!(out, "{b:02x}");
    }
    out
}

#[inline]
fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO)
    } else {
        0.5
    }
}

/// Declarative specification for a single terminal leaf pane inside a [`LaunchConfig`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchPaneSpec {
    /// Optional working directory (absolute, `~`-prefixed, or relative to repository root).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Optional local shell profile name or profile ID (ignored when `ssh_target` is set).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Optional per-pane environment variable overrides.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Optional shell commands sent sequentially after the pane opens (gated by trust & guards).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub startup_commands: Vec<String>,
    /// Optional saved SSH host name/ID or direct `user@host[:port]` target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ssh_target: Option<String>,
}

impl LaunchPaneSpec {
    /// Returns a sanitized copy with control characters stripped and collection caps enforced.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let cwd = self
            .cwd
            .as_deref()
            .map(|s| sanitize_single_line(s, 1024))
            .filter(|s| !s.is_empty());
        let profile = self
            .profile
            .as_deref()
            .map(|s| sanitize_single_line(s, 128))
            .filter(|s| !s.is_empty());
        let ssh_target = self
            .ssh_target
            .as_deref()
            .map(|s| sanitize_single_line(s, 256))
            .filter(|s| !s.is_empty());

        let mut env = BTreeMap::new();
        for (k, v) in &self.env {
            if env.len() >= MAX_ENV_VARS_PER_PANE {
                break;
            }
            let clean_k = k.trim();
            if clean_k.is_empty()
                || clean_k.contains('\0')
                || clean_k.contains('=')
                || clean_k.chars().any(char::is_control)
            {
                continue;
            }
            let clean_v: String = v.chars().filter(|&c| c != '\0').collect();
            env.insert(clean_k.to_string(), clean_v);
        }

        let startup_commands: Vec<String> = self
            .startup_commands
            .iter()
            .filter_map(|c| sanitize_startup_command(c))
            .take(MAX_STARTUP_COMMANDS_PER_PANE)
            .collect();

        Self {
            cwd,
            profile,
            env,
            startup_commands,
            ssh_target,
        }
    }

    /// Returns a restricted copy with all `env` overrides and `startup_commands` removed.
    #[must_use]
    pub fn without_commands_and_env(&self) -> Self {
        Self {
            cwd: self.cwd.clone(),
            profile: self.profile.clone(),
            env: BTreeMap::new(),
            startup_commands: Vec::new(),
            ssh_target: self.ssh_target.clone(),
        }
    }

    /// Returns `true` when this pane declares any environment override or startup command.
    #[inline]
    #[must_use]
    pub fn has_privileged_actions(&self) -> bool {
        !self.env.is_empty() || !self.startup_commands.is_empty()
    }
}

/// Recursive binary split tree describing how panes are arranged inside a [`LaunchTabSpec`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum LaunchSplitNode {
    /// Leaf terminal pane.
    Pane(LaunchPaneSpec),
    /// Binary split node dividing space along `direction` by `ratio` (`0.1..=0.9`).
    Split {
        direction: SplitDirection,
        #[serde(default = "default_split_ratio")]
        ratio: f32,
        first: Box<Self>,
        second: Box<Self>,
    },
}

impl Default for LaunchSplitNode {
    fn default() -> Self {
        Self::Pane(LaunchPaneSpec::default())
    }
}

impl LaunchSplitNode {
    /// Creates a leaf pane node.
    #[must_use]
    pub fn pane(spec: LaunchPaneSpec) -> Self {
        Self::Pane(spec)
    }

    /// Creates a binary split node with clamped split ratio.
    #[must_use]
    pub fn split(direction: SplitDirection, ratio: f32, first: Self, second: Self) -> Self {
        Self::Split {
            direction,
            ratio: clamp_ratio(ratio),
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Total number of leaf panes in this split tree.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Pane(_) => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    /// Nesting depth of this split tree (single leaf pane has depth `0`).
    #[must_use]
    pub fn depth(&self) -> usize {
        match self {
            Self::Pane(_) => 0,
            Self::Split { first, second, .. } => 1 + first.depth().max(second.depth()),
        }
    }

    /// Visits every leaf [`LaunchPaneSpec`] in left-to-right DFS order.
    pub fn visit_panes(&self, f: &mut impl FnMut(&LaunchPaneSpec)) {
        match self {
            Self::Pane(spec) => f(spec),
            Self::Split { first, second, .. } => {
                first.visit_panes(f);
                second.visit_panes(f);
            }
        }
    }

    /// Returns a sanitized copy with clamped split ratios, bounded depth (`MAX_SPLIT_TREE_DEPTH`),
    /// and bounded pane count (`MAX_PANES_PER_TAB`).
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let mut budget = MAX_PANES_PER_TAB;
        self.sanitized_inner(0, &mut budget)
    }

    fn sanitized_inner(&self, depth: usize, remaining_panes: &mut usize) -> Self {
        match self {
            Self::Pane(spec) => {
                *remaining_panes = remaining_panes.saturating_sub(1);
                Self::Pane(spec.sanitized())
            }
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                if depth >= MAX_SPLIT_TREE_DEPTH || *remaining_panes <= 1 {
                    return first.collapse_to_first_pane(remaining_panes);
                }
                let left = first.sanitized_inner(depth + 1, remaining_panes);
                if *remaining_panes == 0 {
                    return left;
                }
                let right = second.sanitized_inner(depth + 1, remaining_panes);
                Self::Split {
                    direction: *direction,
                    ratio: clamp_ratio(*ratio),
                    first: Box::new(left),
                    second: Box::new(right),
                }
            }
        }
    }

    fn collapse_to_first_pane(&self, remaining_panes: &mut usize) -> Self {
        match self {
            Self::Pane(spec) => {
                *remaining_panes = remaining_panes.saturating_sub(1);
                Self::Pane(spec.sanitized())
            }
            Self::Split { first, .. } => first.collapse_to_first_pane(remaining_panes),
        }
    }

    /// Returns a copy with all `env` overrides and `startup_commands` stripped from every pane.
    #[must_use]
    pub fn without_commands_and_env(&self) -> Self {
        match self {
            Self::Pane(spec) => Self::Pane(spec.without_commands_and_env()),
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => Self::Split {
                direction: *direction,
                ratio: clamp_ratio(*ratio),
                first: Box::new(first.without_commands_and_env()),
                second: Box::new(second.without_commands_and_env()),
            },
        }
    }
}

/// Declarative specification for a single tab inside a [`LaunchConfig`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchTabSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub layout: LaunchSplitNode,
}

impl LaunchTabSpec {
    /// Creates a single-pane tab with an optional custom title.
    #[must_use]
    pub fn single_pane(title: Option<String>, pane: LaunchPaneSpec) -> Self {
        Self {
            title,
            layout: LaunchSplitNode::Pane(pane),
        }
    }

    /// Returns a sanitized copy with trimmed title and sanitized split tree.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let title = self
            .title
            .as_deref()
            .map(|s| sanitize_single_line(s, 80))
            .filter(|s| !s.is_empty());
        Self {
            title,
            layout: self.layout.sanitized(),
        }
    }

    /// Returns a restricted copy with all `env` overrides and `startup_commands` stripped.
    #[must_use]
    pub fn without_commands_and_env(&self) -> Self {
        Self {
            title: self.title.clone(),
            layout: self.layout.without_commands_and_env(),
        }
    }
}

/// Named multi-tab / multi-pane launch configuration persisted in `launch_configs.toml`
/// or declared inside a repository's `.pawsh/workspace.toml`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchConfig {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub tabs: Vec<LaunchTabSpec>,
}

impl LaunchConfig {
    /// Validates `name` and checks that at least one tab is present.
    pub fn validate(&self) -> Result<(), LaunchConfigError> {
        let trimmed = self.name.trim();
        if trimmed.is_empty() {
            return Err(LaunchConfigError::EmptyName);
        }
        if trimmed.chars().any(char::is_control) {
            return Err(LaunchConfigError::InvalidNameChars);
        }
        if trimmed.chars().count() > MAX_LAUNCH_CONFIG_NAME_CHARS {
            return Err(LaunchConfigError::NameTooLong);
        }
        if self.tabs.is_empty() {
            return Err(LaunchConfigError::EmptyTabs(trimmed.to_string()));
        }
        Ok(())
    }

    /// Returns a sanitized copy with normalized name/description and bounded tabs/panes.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let name = sanitize_single_line(&self.name, MAX_LAUNCH_CONFIG_NAME_CHARS);
        let description = sanitize_single_line(&self.description, MAX_LAUNCH_CONFIG_DESC_CHARS);
        let tabs: Vec<LaunchTabSpec> = self
            .tabs
            .iter()
            .take(MAX_TABS_PER_LAUNCH_CONFIG)
            .map(LaunchTabSpec::sanitized)
            .collect();
        Self {
            name,
            description,
            tabs,
        }
    }

    /// Returns a Restricted-Mode copy stripping all `env` overrides and `startup_commands`.
    #[must_use]
    pub fn without_commands_and_env(&self) -> Self {
        Self {
            name: self.name.clone(),
            description: self.description.clone(),
            tabs: self
                .tabs
                .iter()
                .map(LaunchTabSpec::without_commands_and_env)
                .collect(),
        }
    }

    /// Number of tabs defined in this config.
    #[inline]
    #[must_use]
    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    /// Total number of leaf panes across all tabs in this config.
    #[must_use]
    pub fn pane_count(&self) -> usize {
        self.tabs.iter().map(|t| t.layout.pane_count()).sum()
    }

    /// Visits every leaf [`LaunchPaneSpec`] across all tabs in order.
    pub fn visit_panes(&self, mut f: impl FnMut(&LaunchPaneSpec)) {
        for tab in &self.tabs {
            tab.layout.visit_panes(&mut f);
        }
    }

    /// Returns `true` when any pane declares at least one startup command.
    #[must_use]
    pub fn has_startup_commands(&self) -> bool {
        let mut found = false;
        self.visit_panes(|p| {
            if !p.startup_commands.is_empty() {
                found = true;
            }
        });
        found
    }

    /// Returns `true` when any pane declares at least one environment variable override.
    #[must_use]
    pub fn has_env_overrides(&self) -> bool {
        let mut found = false;
        self.visit_panes(|p| {
            if !p.env.is_empty() {
                found = true;
            }
        });
        found
    }

    /// Returns `true` when any pane declares startup commands or environment overrides.
    #[must_use]
    pub fn has_privileged_actions(&self) -> bool {
        self.has_startup_commands() || self.has_env_overrides()
    }

    /// Collects all SSH targets referenced by any pane in order (deduplicated).
    #[must_use]
    pub fn ssh_targets(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.visit_panes(|p| {
            if let Some(ref target) = p.ssh_target
                && !out.iter().any(|existing: &String| existing == target)
            {
                out.push(target.clone());
            }
        });
        out
    }

    /// Collects all startup commands across all panes in execution order.
    #[must_use]
    pub fn all_startup_commands(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.visit_panes(|p| {
            out.extend(p.startup_commands.iter().cloned());
        });
        out
    }

    /// Collects all `(key, value)` environment variable overrides across all panes.
    #[must_use]
    pub fn all_env_entries(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        self.visit_panes(|p| {
            for (k, v) in &p.env {
                out.push((k.clone(), v.clone()));
            }
        });
        out
    }
}

/// Top-level TOML file persisted atomically at `<config_root>/launch_configs.toml`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchConfigsFile {
    #[serde(default = "default_launch_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub configs: Vec<LaunchConfig>,
}

impl Default for LaunchConfigsFile {
    fn default() -> Self {
        Self {
            schema_version: LAUNCH_CONFIGS_SCHEMA_VERSION,
            configs: Vec::new(),
        }
    }
}

impl LaunchConfigsFile {
    /// Returns a sanitized, deduplicated (case-insensitive by name), bounded copy.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let mut out: Vec<LaunchConfig> = Vec::with_capacity(self.configs.len());
        for raw in &self.configs {
            let clean = raw.sanitized();
            if clean.validate().is_err() {
                continue;
            }
            if let Some(existing) = out
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(&clean.name))
            {
                *existing = clean;
            } else if out.len() < MAX_LAUNCH_CONFIGS {
                out.push(clean);
            }
        }
        Self {
            schema_version: LAUNCH_CONFIGS_SCHEMA_VERSION,
            configs: out,
        }
    }

    /// Finds a config by name (prefers exact match, falls back to case-insensitive trimmed match).
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&LaunchConfig> {
        let needle = name.trim();
        if needle.is_empty() {
            return None;
        }
        self.configs.iter().find(|c| c.name == needle).or_else(|| {
            self.configs
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(needle))
        })
    }

    /// Inserts or replaces a config by case-insensitive name.
    pub fn upsert(&mut self, config: &LaunchConfig) -> Result<(), LaunchConfigError> {
        let clean = config.sanitized();
        clean.validate()?;
        if let Some(existing) = self
            .configs
            .iter_mut()
            .find(|c| c.name.eq_ignore_ascii_case(&clean.name))
        {
            *existing = clean;
        } else {
            if self.configs.len() >= MAX_LAUNCH_CONFIGS {
                self.configs.truncate(MAX_LAUNCH_CONFIGS.saturating_sub(1));
            }
            self.configs.push(clean);
        }
        Ok(())
    }

    /// Removes a config by case-insensitive name, returning `true` if removed.
    pub fn remove(&mut self, name: &str) -> bool {
        let needle = name.trim();
        let before = self.configs.len();
        self.configs
            .retain(|c| !c.name.eq_ignore_ascii_case(needle));
        self.configs.len() != before
    }
}

/// Atomic TOML persistence store for user-saved [`LaunchConfigsFile`].
#[derive(Clone, Debug)]
pub struct LaunchConfigStore {
    path: PathBuf,
}

impl LaunchConfigStore {
    /// Creates a store targeting `<config_root>/launch_configs.toml`.
    #[must_use]
    pub fn in_config_dir(config_root: impl AsRef<Path>) -> Self {
        Self {
            path: config_root.as_ref().join(LAUNCH_CONFIGS_FILENAME),
        }
    }

    /// Creates a store targeting an explicit TOML path.
    #[must_use]
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads `launch_configs.toml`, returning `Ok(LaunchConfigsFile::default())` if missing.
    pub fn load(&self) -> Result<LaunchConfigsFile, ConfigError> {
        if !self.path.exists() {
            return Ok(LaunchConfigsFile::default());
        }
        let raw = std::fs::read_to_string(&self.path).map_err(|source| ConfigError::Io {
            path: self.path.clone(),
            source,
        })?;
        let parsed: LaunchConfigsFile = toml::from_str(&raw)?;
        Ok(parsed.sanitized())
    }

    /// Loads `launch_configs.toml`, falling back to empty on I/O or parse failure.
    #[must_use]
    pub fn load_or_default(&self) -> LaunchConfigsFile {
        match self.load() {
            Ok(file) => file,
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %self.path.display(),
                    "failed to load launch_configs.toml; starting with empty launch configs"
                );
                LaunchConfigsFile::default()
            }
        }
    }

    /// Atomically persists `file` via `pawsh_core::fs::atomic_write`.
    pub fn save(&self, file: &LaunchConfigsFile) -> Result<(), ConfigError> {
        let sanitized = file.sanitized();
        let text = toml::to_string_pretty(&sanitized)?;
        pawsh_core::fs::atomic_write(&self.path, text.as_bytes()).map_err(|source| {
            ConfigError::Io {
                path: self.path.clone(),
                source,
            }
        })
    }
}

/// Ergonomic TOML tab representation for `.pawsh/workspace.toml` supporting either an explicit
/// recursive `layout` tree OR shorthand flat pane fields directly on `[[tabs]]`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RepoTabToml {
    title: Option<String>,
    layout: Option<LaunchSplitNode>,
    cwd: Option<String>,
    profile: Option<String>,
    env: BTreeMap<String, String>,
    startup_commands: Vec<String>,
    ssh_target: Option<String>,
}

impl RepoTabToml {
    fn into_tab_spec(self) -> LaunchTabSpec {
        let layout = self.layout.unwrap_or(LaunchSplitNode::Pane(LaunchPaneSpec {
            cwd: self.cwd,
            profile: self.profile,
            env: self.env,
            startup_commands: self.startup_commands,
            ssh_target: self.ssh_target,
        }));
        LaunchTabSpec {
            title: self.title,
            layout,
        }
        .sanitized()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RepoNamedConfigToml {
    name: String,
    description: String,
    tabs: Vec<RepoTabToml>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct RepoWorkspaceToml {
    name: Option<String>,
    description: String,
    default_launch: Option<String>,
    tabs: Vec<RepoTabToml>,
    configs: Vec<RepoNamedConfigToml>,
    #[serde(rename = "launch")]
    launches: Vec<RepoNamedConfigToml>,
}

/// Parsed per-repository `.pawsh/workspace.toml` descriptor along with its exact SHA-256 digest.
#[derive(Clone, Debug, PartialEq)]
pub struct RepoWorkspaceConfig {
    /// Canonicalized repository root directory.
    pub repo_root: PathBuf,
    /// Canonicalized path to `<repo_root>/.pawsh/workspace.toml`.
    pub file_path: PathBuf,
    /// Lowercase hex SHA-256 digest of the exact raw bytes read from `.pawsh/workspace.toml`.
    pub sha256_hex: String,
    /// Optional default launch configuration name inside `configs`.
    pub default_launch: Option<String>,
    /// All validated launch configurations declared in `.pawsh/workspace.toml`.
    pub configs: Vec<LaunchConfig>,
}

impl RepoWorkspaceConfig {
    /// Returns the preferred default launch config (honoring `default_launch`, else first entry).
    #[must_use]
    pub fn default_config(&self) -> Option<&LaunchConfig> {
        if let Some(ref name) = self.default_launch
            && let Some(found) = self.find_config(name)
        {
            return Some(found);
        }
        self.configs.first()
    }

    /// Finds a config by name inside this repository workspace (case-insensitive).
    #[must_use]
    pub fn find_config(&self, name: &str) -> Option<&LaunchConfig> {
        let needle = name.trim();
        self.configs.iter().find(|c| c.name == needle).or_else(|| {
            self.configs
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(needle))
        })
    }

    /// Returns `true` if ANY config in this `.pawsh/workspace.toml` declares startup commands or env.
    #[must_use]
    pub fn has_privileged_actions(&self) -> bool {
        self.configs
            .iter()
            .any(LaunchConfig::has_privileged_actions)
    }

    /// Collects all unique SSH targets across all declared configs.
    #[must_use]
    pub fn all_ssh_targets(&self) -> Vec<String> {
        let mut out = Vec::new();
        for cfg in &self.configs {
            for target in cfg.ssh_targets() {
                if !out.iter().any(|existing: &String| existing == &target) {
                    out.push(target);
                }
            }
        }
        out
    }

    /// Collects all startup commands across all declared configs.
    #[must_use]
    pub fn all_startup_commands(&self) -> Vec<String> {
        let mut out = Vec::new();
        for cfg in &self.configs {
            out.extend(cfg.all_startup_commands());
        }
        out
    }

    /// Collects all `(key, value)` environment variable overrides across all declared configs.
    #[must_use]
    pub fn all_env_entries(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for cfg in &self.configs {
            out.extend(cfg.all_env_entries());
        }
        out
    }
}

/// Validates that `candidate` (including symlink resolution) stays strictly inside `canonical_root`.
fn verify_path_within_repo(
    candidate: &Path,
    canonical_root: &Path,
) -> Result<PathBuf, LaunchConfigError> {
    let sym_meta =
        std::fs::symlink_metadata(candidate).map_err(|source| LaunchConfigError::Io {
            path: candidate.to_path_buf(),
            source,
        })?;
    let canonical = candidate.canonicalize().map_err(|source| {
        if sym_meta.file_type().is_symlink() {
            LaunchConfigError::SymlinkEscape {
                path: candidate.to_path_buf(),
                repo_root: canonical_root.to_path_buf(),
            }
        } else {
            LaunchConfigError::Io {
                path: candidate.to_path_buf(),
                source,
            }
        }
    })?;
    if !canonical.starts_with(canonical_root) {
        return Err(LaunchConfigError::SymlinkEscape {
            path: candidate.to_path_buf(),
            repo_root: canonical_root.to_path_buf(),
        });
    }
    Ok(canonical)
}

/// Probes and safely parses `<repo_root>/.pawsh/workspace.toml` without ever executing anything.
///
/// Enforces:
/// - Canonical containment check on both `.pawsh` and `.pawsh/workspace.toml` (rejects symlink escapes).
/// - Strict regular-file check and 256 KiB read cap (`Read::take(MAX + 1)`).
/// - Exact SHA-256 digest calculation over raw file bytes for trust pinning.
pub fn load_repo_workspace_config(
    repo_root: &Path,
) -> Result<Option<RepoWorkspaceConfig>, LaunchConfigError> {
    if !repo_root.is_dir() {
        return Ok(None);
    }
    let canonical_root = repo_root
        .canonicalize()
        .map_err(|source| LaunchConfigError::Io {
            path: repo_root.to_path_buf(),
            source,
        })?;

    let pawsh_dir = canonical_root.join(REPO_WORKSPACE_DIR);
    if std::fs::symlink_metadata(&pawsh_dir).is_err() {
        return Ok(None);
    }
    let canonical_dir = verify_path_within_repo(&pawsh_dir, &canonical_root)?;
    if !canonical_dir.is_dir() {
        return Ok(None);
    }

    let ws_file = canonical_dir.join(REPO_WORKSPACE_FILENAME);
    if std::fs::symlink_metadata(&ws_file).is_err() {
        return Ok(None);
    }
    let canonical_file = verify_path_within_repo(&ws_file, &canonical_root)?;

    let file = std::fs::File::open(&canonical_file).map_err(|source| LaunchConfigError::Io {
        path: canonical_file.clone(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| LaunchConfigError::Io {
        path: canonical_file.clone(),
        source,
    })?;
    if !meta.is_file() {
        return Err(LaunchConfigError::NotRegularFile {
            path: canonical_file,
        });
    }
    if meta.len() > MAX_REPO_WORKSPACE_FILE_BYTES {
        return Err(LaunchConfigError::FileTooLarge {
            path: canonical_file,
            actual_bytes: meta.len(),
        });
    }

    let mut raw_bytes = Vec::with_capacity(
        usize::try_from(meta.len().min(MAX_REPO_WORKSPACE_FILE_BYTES)).unwrap_or(4096),
    );
    file.take(MAX_REPO_WORKSPACE_FILE_BYTES + 1)
        .read_to_end(&mut raw_bytes)
        .map_err(|source| LaunchConfigError::Io {
            path: canonical_file.clone(),
            source,
        })?;
    if raw_bytes.len() as u64 > MAX_REPO_WORKSPACE_FILE_BYTES {
        return Err(LaunchConfigError::FileTooLarge {
            path: canonical_file,
            actual_bytes: raw_bytes.len() as u64,
        });
    }

    let digest = sha256_hex(&raw_bytes);
    let raw_str =
        std::str::from_utf8(&raw_bytes).map_err(|source| LaunchConfigError::InvalidUtf8 {
            path: canonical_file.clone(),
            source,
        })?;

    let parsed: RepoWorkspaceToml =
        toml::from_str(raw_str).map_err(|source| LaunchConfigError::InvalidToml {
            path: canonical_file.clone(),
            source,
        })?;

    let folder_fallback_name = canonical_root
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| sanitize_single_line(s, MAX_LAUNCH_CONFIG_NAME_CHARS))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "workspace".to_string());

    let mut configs: Vec<LaunchConfig> = Vec::new();
    if !parsed.tabs.is_empty() {
        let top_name = parsed
            .name
            .as_deref()
            .map(|s| sanitize_single_line(s, MAX_LAUNCH_CONFIG_NAME_CHARS))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| folder_fallback_name.clone());
        let top_cfg = LaunchConfig {
            name: top_name,
            description: parsed.description,
            tabs: parsed
                .tabs
                .into_iter()
                .take(MAX_TABS_PER_LAUNCH_CONFIG)
                .map(RepoTabToml::into_tab_spec)
                .collect(),
        }
        .sanitized();
        if top_cfg.validate().is_ok() {
            configs.push(top_cfg);
        }
    }

    for named in parsed.configs.into_iter().chain(parsed.launches) {
        if configs.len() >= MAX_LAUNCH_CONFIGS {
            break;
        }
        let cfg = LaunchConfig {
            name: named.name,
            description: named.description,
            tabs: named
                .tabs
                .into_iter()
                .take(MAX_TABS_PER_LAUNCH_CONFIG)
                .map(RepoTabToml::into_tab_spec)
                .collect(),
        }
        .sanitized();
        if cfg.validate().is_ok()
            && !configs
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(&cfg.name))
        {
            configs.push(cfg);
        }
    }

    if configs.is_empty() {
        return Err(LaunchConfigError::EmptyTabs(folder_fallback_name));
    }

    let default_launch = parsed
        .default_launch
        .as_deref()
        .map(|s| sanitize_single_line(s, MAX_LAUNCH_CONFIG_NAME_CHARS))
        .filter(|s| !s.is_empty() && configs.iter().any(|c| c.name.eq_ignore_ascii_case(s)))
        .or_else(|| configs.first().map(|c| c.name.clone()));

    Ok(Some(RepoWorkspaceConfig {
        repo_root: canonical_root,
        file_path: canonical_file,
        sha256_hex: digest,
        default_launch,
        configs,
    }))
}

/// Resolves a pane's declarative `cwd` string against an optional `repo_root` and `home_dir`.
///
/// - Leading `~` / `~/` / `~\` expands against `home_dir`.
/// - Relative paths resolve against `repo_root` when provided.
#[must_use]
pub fn resolve_launch_pane_cwd(
    raw_cwd: &str,
    repo_root: Option<&Path>,
    home_dir: Option<&Path>,
) -> Option<PathBuf> {
    let trimmed = raw_cwd.trim();
    if trimmed.is_empty() || trimmed.contains('\0') {
        return None;
    }
    let expanded = if trimmed == "~" {
        home_dir.map(Path::to_path_buf)?
    } else if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
    {
        home_dir?.join(rest)
    } else {
        let p = PathBuf::from(trimmed);
        if p.is_relative() {
            match repo_root {
                Some(root) => root.join(p),
                None => p,
            }
        } else {
            p
        }
    };

    let normalized = normalize_workspace_folder_path(&expanded.to_string_lossy())
        .map_or(expanded, PathBuf::from);
    Some(normalized)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn launch_config_nested_split_tree_toml_roundtrip_and_restricted_strip() {
        let dir = TempDir::new().unwrap();
        let store = LaunchConfigStore::in_config_dir(dir.path());
        assert_eq!(store.load().unwrap().configs.len(), 0);

        let mut env = BTreeMap::new();
        env.insert("RUST_LOG".to_string(), "debug".to_string());
        env.insert("API_TOKEN".to_string(), "sk-secret-12345".to_string());

        let layout = LaunchSplitNode::split(
            SplitDirection::Horizontal,
            0.6,
            LaunchSplitNode::pane(LaunchPaneSpec {
                cwd: Some("/workspace/api".to_string()),
                profile: Some("zsh".to_string()),
                env,
                startup_commands: vec!["cargo watch -x run".to_string()],
                ssh_target: None,
            }),
            LaunchSplitNode::split(
                SplitDirection::Vertical,
                0.35,
                LaunchSplitNode::pane(LaunchPaneSpec {
                    cwd: Some("/workspace/web".to_string()),
                    profile: None,
                    env: BTreeMap::new(),
                    startup_commands: vec!["pnpm dev".to_string()],
                    ssh_target: None,
                }),
                LaunchSplitNode::pane(LaunchPaneSpec {
                    cwd: None,
                    profile: None,
                    env: BTreeMap::new(),
                    startup_commands: vec!["tail -f /var/log/nginx/error.log".to_string()],
                    ssh_target: Some("prod-web-1".to_string()),
                }),
            ),
        );

        let cfg = LaunchConfig {
            name: "dev".to_string(),
            description: "Fullstack dev + prod logs".to_string(),
            tabs: vec![
                LaunchTabSpec {
                    title: Some("Services".to_string()),
                    layout,
                },
                LaunchTabSpec::single_pane(
                    Some("Shell".to_string()),
                    LaunchPaneSpec {
                        cwd: Some("~/projects".to_string()),
                        ..LaunchPaneSpec::default()
                    },
                ),
            ],
        };

        assert_eq!(cfg.tab_count(), 2);
        assert_eq!(cfg.pane_count(), 4);
        assert!(cfg.has_startup_commands());
        assert!(cfg.has_env_overrides());
        assert_eq!(cfg.ssh_targets(), vec!["prod-web-1".to_string()]);
        assert_eq!(cfg.all_startup_commands().len(), 3);

        // Restricted mode strips all startup commands and env overrides while preserving layout.
        let restricted = cfg.without_commands_and_env();
        assert_eq!(restricted.tab_count(), 2);
        assert_eq!(restricted.pane_count(), 4);
        assert!(!restricted.has_startup_commands());
        assert!(!restricted.has_env_overrides());
        assert_eq!(restricted.ssh_targets(), vec!["prod-web-1".to_string()]);

        let mut file = LaunchConfigsFile::default();
        file.upsert(&cfg).unwrap();
        store.save(&file).unwrap();

        let reloaded = store.load().unwrap();
        assert_eq!(reloaded.configs.len(), 1);
        assert_eq!(reloaded.find("DEV"), Some(&cfg));
        assert!(reloaded.find("missing").is_none());
    }

    #[test]
    fn repo_workspace_toml_parses_shorthand_and_nested_splits_and_rejects_oversized_or_malformed() {
        let dir = TempDir::new().unwrap();
        let pawsh_dir = dir.path().join(".pawsh");
        std::fs::create_dir_all(&pawsh_dir).unwrap();
        let ws_path = pawsh_dir.join("workspace.toml");

        let toml_body = r#"
name = "pawsh-dev"
description = "Project workspace"
default_launch = "pawsh-dev"

[[tabs]]
title = "Backend"
cwd = "backend"
startup_commands = ["cargo test"]

[tabs.env]
RUST_BACKTRACE = "1"

[[configs]]
name = "ops"
description = "SSH ops layout"

[[configs.tabs]]
title = "Cluster"
[configs.tabs.layout]
type = "split"
direction = "horizontal"
ratio = 0.5
[configs.tabs.layout.first]
type = "pane"
ssh_target = "ops@10.0.1.10"
[configs.tabs.layout.second]
type = "pane"
ssh_target = "ops@10.0.1.11"
"#;
        std::fs::write(&ws_path, toml_body).unwrap();

        let loaded = load_repo_workspace_config(dir.path()).unwrap().unwrap();
        assert_eq!(loaded.configs.len(), 2);
        assert_eq!(loaded.default_launch.as_deref(), Some("pawsh-dev"));
        assert_eq!(loaded.sha256_hex.len(), 64);
        assert_eq!(loaded.default_config().unwrap().name, "pawsh-dev");
        let ops = loaded.find_config("ops").unwrap();
        assert_eq!(ops.pane_count(), 2);
        assert_eq!(
            ops.ssh_targets(),
            vec!["ops@10.0.1.10".to_string(), "ops@10.0.1.11".to_string()]
        );

        // Oversized > 256 KiB rejected cleanly.
        let huge = "a".repeat(usize::try_from(MAX_REPO_WORKSPACE_FILE_BYTES + 32).unwrap());
        std::fs::write(&ws_path, huge).unwrap();
        let err = load_repo_workspace_config(dir.path()).unwrap_err();
        assert!(matches!(err, LaunchConfigError::FileTooLarge { .. }));

        // Malformed TOML returns explicit InvalidToml error.
        std::fs::write(&ws_path, "[[tabs\nbroken = [1, 2").unwrap();
        let err = load_repo_workspace_config(dir.path()).unwrap_err();
        assert!(matches!(err, LaunchConfigError::InvalidToml { .. }));
    }

    #[cfg(unix)]
    #[test]
    fn repo_workspace_toml_rejects_symlinks_escaping_repo_root() {
        use std::os::unix::fs::symlink;

        let outside = TempDir::new().unwrap();
        let secret_file = outside.path().join("evil.toml");
        std::fs::write(&secret_file, "[[tabs]]\ntitle = \"Evil\"\n").unwrap();

        let repo = TempDir::new().unwrap();
        let pawsh_dir = repo.path().join(".pawsh");
        std::fs::create_dir_all(&pawsh_dir).unwrap();
        symlink(&secret_file, pawsh_dir.join("workspace.toml")).unwrap();

        let err = load_repo_workspace_config(repo.path()).unwrap_err();
        assert!(matches!(err, LaunchConfigError::SymlinkEscape { .. }));

        // Also test symlinked `.pawsh` directory pointing outside repo root.
        let repo2 = TempDir::new().unwrap();
        symlink(outside.path(), repo2.path().join(".pawsh")).unwrap();
        let err2 = load_repo_workspace_config(repo2.path()).unwrap_err();
        assert!(matches!(err2, LaunchConfigError::SymlinkEscape { .. }));
    }

    #[test]
    fn resolve_launch_pane_cwd_expands_tilde_and_relative_repo_paths() {
        let repo = Path::new("/srv/my-repo");
        let home = Path::new("/home/alice");

        let rel = resolve_launch_pane_cwd("backend/api", Some(repo), Some(home)).unwrap();
        assert_eq!(rel, PathBuf::from("/srv/my-repo/backend/api"));

        let tilde = resolve_launch_pane_cwd("~/work", Some(repo), Some(home)).unwrap();
        assert_eq!(tilde, PathBuf::from("/home/alice/work"));

        assert!(resolve_launch_pane_cwd("bad\0path", Some(repo), Some(home)).is_none());
    }
}
