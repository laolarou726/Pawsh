//! Opt-in workspace session restoration settings (`[workspace]` in `config.toml`),
//! serializable multi-window/tab/split-pane persistence schema ([`WorkspaceState`]),
//! closed-tab history entry type ([`ClosedTabEntry`]), and atomic [`WorkspaceStore`].

use crate::store::ConfigError;
use pawsh_core::{LayoutNode, SessionTarget, SplitDirection};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Current schema version for persisted `workspace.json` files.
pub const WORKSPACE_STATE_VERSION: u32 = 1;

const fn default_restore_window_bounds() -> bool {
    true
}

const fn default_max_closed_tab_history() -> usize {
    WorkspaceSettings::DEFAULT_MAX_CLOSED_TAB_HISTORY
}

const fn default_scrollback_max_lines() -> usize {
    WorkspaceSettings::DEFAULT_SCROLLBACK_MAX_LINES
}

const fn default_ssh_port() -> u16 {
    22
}

const fn default_schema_version() -> u32 {
    WORKSPACE_STATE_VERSION
}

/// Core workspace persistence settings under `[workspace]` in `config.toml`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct WorkspaceSettings {
    /// Opt-in restoration of open tabs, split layouts, CWDs, and session targets on startup
    /// (default `false` so fresh launches start clean unless the user opts in).
    pub restore_workspace: bool,
    /// Restore window bounds (position, dimensions, maximized state) when restoring workspace
    /// (default `true`).
    #[serde(default = "default_restore_window_bounds")]
    pub restore_window_bounds: bool,
    /// Maximum number of recently closed tabs kept for `Reopen Closed Tab` (`0..=100`, default `20`).
    #[serde(default = "default_max_closed_tab_history")]
    pub max_closed_tab_history: usize,
    /// Opt-in persistence of compressed per-pane scrollback history on workspace save/restore
    /// (default `false` for privacy and zero disk writes unless explicitly enabled).
    #[serde(default)]
    pub persist_scrollback: bool,
    /// Maximum number of scrollback lines persisted per pane (`100..=100_000`, default `10_000`).
    #[serde(default = "default_scrollback_max_lines")]
    pub scrollback_max_lines: usize,
    /// Encrypt persisted scrollback snapshots at rest using AEAD (AES-256-GCM) with a random
    /// key stored exclusively in the OS keychain (default `false`).
    #[serde(default)]
    pub encrypt_scrollback: bool,
}

impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            restore_workspace: false,
            restore_window_bounds: default_restore_window_bounds(),
            max_closed_tab_history: Self::DEFAULT_MAX_CLOSED_TAB_HISTORY,
            persist_scrollback: false,
            scrollback_max_lines: Self::DEFAULT_SCROLLBACK_MAX_LINES,
            encrypt_scrollback: false,
        }
    }
}

impl WorkspaceSettings {
    pub const MAX_CLOSED_TAB_HISTORY_LIMIT: usize = 100;
    pub const DEFAULT_MAX_CLOSED_TAB_HISTORY: usize = 20;
    pub const MIN_SCROLLBACK_MAX_LINES: usize = 100;
    pub const MAX_SCROLLBACK_MAX_LINES: usize = 100_000;
    pub const DEFAULT_SCROLLBACK_MAX_LINES: usize = 10_000;

    /// Returns the clamped per-pane persisted scrollback line cap.
    #[inline]
    pub fn effective_scrollback_max_lines(&self) -> usize {
        self.scrollback_max_lines.clamp(
            Self::MIN_SCROLLBACK_MAX_LINES,
            Self::MAX_SCROLLBACK_MAX_LINES,
        )
    }

    /// Returns a clamped copy with numeric bounds sanitized.
    pub fn clamped(&self) -> Self {
        Self {
            restore_workspace: self.restore_workspace,
            restore_window_bounds: self.restore_window_bounds,
            max_closed_tab_history: self
                .max_closed_tab_history
                .min(Self::MAX_CLOSED_TAB_HISTORY_LIMIT),
            persist_scrollback: self.persist_scrollback,
            scrollback_max_lines: self.effective_scrollback_max_lines(),
            encrypt_scrollback: self.encrypt_scrollback,
        }
    }
}

/// Persisted top-level OS window position, dimensions, and display placement.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowBoundsState {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub maximized: bool,
    #[serde(default)]
    pub fullscreen: bool,
    #[serde(default)]
    pub display_id: Option<u32>,
}

impl WindowBoundsState {
    pub const MIN_WIDTH: f32 = 240.0;
    pub const MIN_HEIGHT: f32 = 160.0;

    /// Returns `true` when all coordinates are finite and dimensions are usable.
    pub fn is_valid(&self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width >= Self::MIN_WIDTH
            && self.height >= Self::MIN_HEIGHT
    }

    /// Returns `Some(*self)` when valid, or `None` if corrupted/non-finite.
    pub fn sanitized(&self) -> Option<Self> {
        self.is_valid().then_some(*self)
    }
}

/// Serializable reference to a pane's terminal session target without persisting secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PersistedSessionRef {
    /// Local PTY shell session with optional profile ID, shell override, and last known CWD.
    Local {
        #[serde(default)]
        profile_id: Option<String>,
        #[serde(default)]
        program: Option<String>,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default)]
        cwd: Option<PathBuf>,
    },
    /// SSH session referencing a saved host profile ID and/or connection target metadata.
    Ssh {
        #[serde(default)]
        profile_id: Option<String>,
        host: String,
        #[serde(default = "default_ssh_port")]
        port: u16,
        #[serde(default)]
        username: Option<String>,
        #[serde(default)]
        remote_cwd: Option<String>,
    },
    /// Generic transport plugin target descriptor (e.g. serial, container, custom scheme).
    Target {
        target: SessionTarget,
        #[serde(default)]
        cwd: Option<String>,
    },
}

impl PersistedSessionRef {
    /// Constructs a local shell reference with an optional CWD.
    pub fn local(cwd: Option<PathBuf>) -> Self {
        Self::Local {
            profile_id: None,
            program: None,
            args: Vec::new(),
            cwd,
        }
    }

    /// Constructs an SSH target reference from a host and optional saved profile ID.
    pub fn ssh(
        profile_id: Option<String>,
        host: impl Into<String>,
        port: u16,
        username: Option<String>,
    ) -> Self {
        Self::Ssh {
            profile_id,
            host: host.into(),
            port,
            username,
            remote_cwd: None,
        }
    }
}

/// Recursive binary tree persisting a tab's split-pane layout and each leaf's session target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[allow(
    clippy::large_enum_variant,
    reason = "Leaf and Split are symmetric tree nodes serialized with serde tag representation"
)]
pub enum PersistedLayoutNode {
    Leaf {
        pane_key: String,
        #[serde(default)]
        title: Option<String>,
        session: PersistedSessionRef,
    },
    Split {
        direction: SplitDirection,
        /// Fraction of space allocated to `first` (`0.1..=0.9`).
        ratio: f32,
        first: Box<Self>,
        second: Box<Self>,
    },
}

impl PersistedLayoutNode {
    pub fn leaf(pane_key: impl Into<String>, session: PersistedSessionRef) -> Self {
        Self::Leaf {
            pane_key: pane_key.into(),
            title: None,
            session,
        }
    }

    pub fn split(direction: SplitDirection, ratio: f32, first: Self, second: Self) -> Self {
        Self::Split {
            direction,
            ratio: clamp_ratio(ratio),
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Total number of leaf panes in this layout tree.
    pub fn pane_count(&self) -> usize {
        match self {
            Self::Leaf { .. } => 1,
            Self::Split { first, second, .. } => first.pane_count() + second.pane_count(),
        }
    }

    /// Returns `true` if any leaf pane in the tree matches `pane_key`.
    pub fn contains_pane_key(&self, target_key: &str) -> bool {
        match self {
            Self::Leaf { pane_key, .. } => pane_key == target_key,
            Self::Split { first, second, .. } => {
                first.contains_pane_key(target_key) || second.contains_pane_key(target_key)
            }
        }
    }

    /// Returns a copy with every split ratio clamped to [`LayoutNode::MIN_RATIO`]..=[`LayoutNode::MAX_RATIO`].
    pub fn clamped(&self) -> Self {
        match self {
            Self::Leaf {
                pane_key,
                title,
                session,
            } => Self::Leaf {
                pane_key: pane_key.clone(),
                title: title.clone(),
                session: session.clone(),
            },
            Self::Split {
                direction,
                ratio,
                first,
                second,
            } => Self::Split {
                direction: *direction,
                ratio: clamp_ratio(*ratio),
                first: Box::new(first.clamped()),
                second: Box::new(second.clamped()),
            },
        }
    }
}

#[inline]
fn clamp_ratio(ratio: f32) -> f32 {
    if ratio.is_finite() {
        ratio.clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO)
    } else {
        0.5
    }
}

/// Persisted tab group descriptor matching Chrome-style collapsible tab groups (`pawsh.tabs`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersistedTabGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub collapsed: bool,
}

/// Persisted single workspace tab with optional pin/group/color metadata and split-pane layout tree.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PersistedTab {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub focused_pane_key: Option<String>,
    pub layout: PersistedLayoutNode,
}

impl PersistedTab {
    /// Returns a sanitized copy with clamped layout ratios and validated `focused_pane_key`.
    pub fn sanitized(&self) -> Self {
        let layout = self.layout.clamped();
        let focused_pane_key = self
            .focused_pane_key
            .as_ref()
            .filter(|key| layout.contains_pane_key(key))
            .cloned();
        Self {
            id: self.id.clone(),
            title: self.title.clone(),
            color: self.color.clone(),
            pinned: self.pinned,
            group_id: self.group_id.clone(),
            focused_pane_key,
            layout,
        }
    }
}

/// Snapshot of a recently closed tab retained for `Reopen Closed Tab` (`Ctrl+Shift+T` / `Cmd+Shift+T`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClosedTabEntry {
    /// Complete tab snapshot (layout tree, CWDs, SSH refs, title, color, group).
    pub tab: PersistedTab,
    /// Original zero-based tab bar position at close time.
    #[serde(default)]
    pub original_index: usize,
    /// Unix epoch milliseconds when the tab was closed.
    #[serde(default)]
    pub closed_at_epoch_ms: u64,
}

/// Persisted state of a single Pawsh application window.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedWindowState {
    pub id: String,
    pub bounds: Option<WindowBoundsState>,
    pub tabs: Vec<PersistedTab>,
    pub tab_groups: Vec<PersistedTabGroup>,
    pub active_tab_id: Option<String>,
    pub closed_tabs: Vec<ClosedTabEntry>,
}

impl PersistedWindowState {
    /// Returns a sanitized copy with valid bounds, clamped split ratios, valid active tab ID,
    /// and closed-tab history truncated to `max_closed_tabs`.
    pub fn sanitized(&self, max_closed_tabs: usize) -> Self {
        let tabs: Vec<PersistedTab> = self.tabs.iter().map(PersistedTab::sanitized).collect();
        let active_tab_id = self
            .active_tab_id
            .as_ref()
            .filter(|id| tabs.iter().any(|t| &t.id == *id))
            .cloned()
            .or_else(|| tabs.first().map(|t| t.id.clone()));
        let mut closed_tabs: Vec<ClosedTabEntry> = self
            .closed_tabs
            .iter()
            .map(|entry| ClosedTabEntry {
                tab: entry.tab.sanitized(),
                original_index: entry.original_index,
                closed_at_epoch_ms: entry.closed_at_epoch_ms,
            })
            .collect();
        if closed_tabs.len() > max_closed_tabs {
            let keep_from = closed_tabs.len() - max_closed_tabs;
            closed_tabs.drain(..keep_from);
        }

        Self {
            id: self.id.clone(),
            bounds: self.bounds.and_then(|b| b.sanitized()),
            tabs,
            tab_groups: self.tab_groups.clone(),
            active_tab_id,
            closed_tabs,
        }
    }
}

/// Top-level persisted multi-window workspace state saved atomically to `workspace.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WorkspaceState {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub saved_at_epoch_ms: u64,
    pub windows: Vec<PersistedWindowState>,
    pub active_window_id: Option<String>,
}

impl Default for WorkspaceState {
    fn default() -> Self {
        Self {
            schema_version: WORKSPACE_STATE_VERSION,
            saved_at_epoch_ms: 0,
            windows: Vec::new(),
            active_window_id: None,
        }
    }
}

impl WorkspaceState {
    /// Returns `true` if no windows or tabs are recorded.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.windows.iter().all(|w| w.tabs.is_empty())
    }

    /// Total number of open tabs across all persisted windows.
    pub fn total_tab_count(&self) -> usize {
        self.windows.iter().map(|w| w.tabs.len()).sum()
    }

    /// Returns a sanitized copy clamping layout ratios, dropping corrupt bounds,
    /// capping closed-tab history per window, and normalizing `active_window_id`.
    pub fn sanitized(&self, max_closed_tabs: usize) -> Self {
        let windows: Vec<PersistedWindowState> = self
            .windows
            .iter()
            .map(|w| w.sanitized(max_closed_tabs))
            .collect();
        let active_window_id = self
            .active_window_id
            .as_ref()
            .filter(|id| windows.iter().any(|w| &w.id == *id))
            .cloned()
            .or_else(|| windows.first().map(|w| w.id.clone()));

        Self {
            schema_version: WORKSPACE_STATE_VERSION,
            saved_at_epoch_ms: self.saved_at_epoch_ms,
            windows,
            active_window_id,
        }
    }
}

/// Atomic JSON persistence store for [`WorkspaceState`] (`<config_root>/workspace.json`).
#[derive(Clone, Debug)]
pub struct WorkspaceStore {
    path: PathBuf,
}

impl WorkspaceStore {
    /// Creates a store persisting to `<config_root>/workspace.json`.
    pub fn in_config_dir(config_root: impl AsRef<Path>) -> Self {
        Self {
            path: config_root.as_ref().join("workspace.json"),
        }
    }

    /// Creates a store targeting an explicit file path.
    pub fn at_path(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads persisted [`WorkspaceState`], returning `Ok(None)` if no workspace file exists yet.
    pub fn load(&self) -> Result<Option<WorkspaceState>, ConfigError> {
        if !self.path.exists() {
            return Ok(None);
        }
        let raw = std::fs::read_to_string(&self.path).map_err(|source| ConfigError::Io {
            path: self.path.clone(),
            source,
        })?;
        let parsed: WorkspaceState = serde_json::from_str(&raw)?;
        Ok(Some(parsed.sanitized(
            WorkspaceSettings::MAX_CLOSED_TAB_HISTORY_LIMIT,
        )))
    }

    /// Loads persisted [`WorkspaceState`], falling back to [`WorkspaceState::default()`] on missing
    /// file or I/O/parse error.
    pub fn load_or_default(&self) -> WorkspaceState {
        match self.load() {
            Ok(Some(state)) => state,
            Ok(None) => WorkspaceState::default(),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %self.path.display(),
                    "failed to load workspace state; starting with empty workspace"
                );
                WorkspaceState::default()
            }
        }
    }

    /// Atomically persists `state` to disk via write-temp-and-rename.
    pub fn save(&self, state: &WorkspaceState) -> Result<(), ConfigError> {
        let sanitized = state.sanitized(WorkspaceSettings::MAX_CLOSED_TAB_HISTORY_LIMIT);
        let bytes = serde_json::to_vec_pretty(&sanitized)?;
        pawsh_core::fs::atomic_write(&self.path, &bytes).map_err(|source| ConfigError::Io {
            path: self.path.clone(),
            source,
        })
    }

    /// Removes the persisted workspace state file if it exists.
    pub fn clear(&self) -> Result<(), ConfigError> {
        match std::fs::remove_file(&self.path) {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(ConfigError::Io {
                path: self.path.clone(),
                source,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppConfig, ConfigStore};
    use tempfile::TempDir;

    #[test]
    fn workspace_settings_opt_in_default_and_clamping() {
        let def = WorkspaceSettings::default();
        assert!(!def.restore_workspace);
        assert!(def.restore_window_bounds);
        assert_eq!(def.max_closed_tab_history, 20);

        let legacy: AppConfig = toml::from_str("[terminal]\nfont_size = 13.0\n").unwrap();
        assert!(!legacy.workspace.restore_workspace);

        let clamped = WorkspaceSettings {
            restore_workspace: true,
            restore_window_bounds: false,
            max_closed_tab_history: 999,
            ..WorkspaceSettings::default()
        }
        .clamped();
        assert_eq!(
            clamped.max_closed_tab_history,
            WorkspaceSettings::MAX_CLOSED_TAB_HISTORY_LIMIT
        );
    }

    #[test]
    fn workspace_store_atomic_roundtrip_with_splits_groups_cwds_ssh_and_closed_tabs() {
        let dir = TempDir::new().unwrap();
        let config_store = ConfigStore::at_dir(dir.path());
        assert_eq!(config_store.load_workspace_state().unwrap(), None);

        let split_layout = PersistedLayoutNode::split(
            SplitDirection::Horizontal,
            0.65,
            PersistedLayoutNode::leaf(
                "pane-1",
                PersistedSessionRef::Local {
                    profile_id: Some("pwsh-default".to_string()),
                    program: Some("pwsh".to_string()),
                    args: vec!["-NoLogo".to_string()],
                    cwd: Some(PathBuf::from("/workspace/pawsh")),
                },
            ),
            PersistedLayoutNode::split(
                SplitDirection::Vertical,
                0.4,
                PersistedLayoutNode::leaf(
                    "pane-2",
                    PersistedSessionRef::Ssh {
                        profile_id: Some("prod-web-1".to_string()),
                        host: "10.0.1.42".to_string(),
                        port: 2222,
                        username: Some("deploy".to_string()),
                        remote_cwd: Some("/srv/app".to_string()),
                    },
                ),
                PersistedLayoutNode::leaf(
                    "pane-3",
                    PersistedSessionRef::Target {
                        target: SessionTarget::local_default(),
                        cwd: Some("/tmp".to_string()),
                    },
                ),
            ),
        );
        assert_eq!(split_layout.pane_count(), 3);
        assert!(split_layout.contains_pane_key("pane-2"));

        let state = WorkspaceState {
            schema_version: WORKSPACE_STATE_VERSION,
            saved_at_epoch_ms: 1_750_000_000_000,
            active_window_id: Some("win-1".to_string()),
            windows: vec![PersistedWindowState {
                id: "win-1".to_string(),
                bounds: Some(WindowBoundsState {
                    x: 100.0,
                    y: 80.0,
                    width: 1440.0,
                    height: 900.0,
                    maximized: false,
                    fullscreen: false,
                    display_id: Some(1),
                }),
                tab_groups: vec![PersistedTabGroup {
                    id: "grp-prod".to_string(),
                    name: "Production".to_string(),
                    color: "#ef4444".to_string(),
                    collapsed: false,
                }],
                tabs: vec![PersistedTab {
                    id: "tab-1".to_string(),
                    title: Some("Deploy".to_string()),
                    color: Some("#ef4444".to_string()),
                    pinned: true,
                    group_id: Some("grp-prod".to_string()),
                    focused_pane_key: Some("pane-2".to_string()),
                    layout: split_layout,
                }],
                active_tab_id: Some("tab-1".to_string()),
                closed_tabs: vec![ClosedTabEntry {
                    tab: PersistedTab {
                        id: "tab-closed".to_string(),
                        title: Some("Logs".to_string()),
                        color: None,
                        pinned: false,
                        group_id: None,
                        focused_pane_key: Some("pane-c".to_string()),
                        layout: PersistedLayoutNode::leaf(
                            "pane-c",
                            PersistedSessionRef::local(Some(PathBuf::from("/var/log"))),
                        ),
                    },
                    original_index: 1,
                    closed_at_epoch_ms: 1_749_999_999_000,
                }],
            }],
        };

        config_store.save_workspace_state(&state).unwrap();
        let loaded = config_store.load_workspace_state().unwrap().unwrap();
        assert_eq!(loaded, state);
        assert_eq!(loaded.total_tab_count(), 1);
        assert!(!loaded.is_empty());

        // Atomic write leaves no stray temp files alongside workspace.json
        let entries: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        assert_eq!(entries, vec!["workspace.json".to_string()]);

        // Clear removes workspace.json idempotently
        config_store.clear_workspace_state().unwrap();
        config_store.clear_workspace_state().unwrap();
        assert_eq!(config_store.load_workspace_state().unwrap(), None);
    }

    #[test]
    fn workspace_state_sanitizes_invalid_bounds_ratios_and_caps_closed_history() {
        let mut closed = Vec::new();
        for idx in 0..5 {
            closed.push(ClosedTabEntry {
                tab: PersistedTab {
                    id: format!("closed-{idx}"),
                    title: None,
                    color: None,
                    pinned: false,
                    group_id: None,
                    focused_pane_key: Some("missing-pane".to_string()),
                    layout: PersistedLayoutNode::leaf("p", PersistedSessionRef::local(None)),
                },
                original_index: idx,
                closed_at_epoch_ms: idx as u64,
            });
        }

        let dirty = WorkspaceState {
            schema_version: 1,
            saved_at_epoch_ms: 42,
            active_window_id: Some("nonexistent".to_string()),
            windows: vec![PersistedWindowState {
                id: "w1".to_string(),
                bounds: Some(WindowBoundsState {
                    x: f32::NAN,
                    y: 0.0,
                    width: 100.0,
                    height: 100.0,
                    maximized: false,
                    fullscreen: false,
                    display_id: None,
                }),
                tabs: vec![PersistedTab {
                    id: "t1".to_string(),
                    title: None,
                    color: None,
                    pinned: false,
                    group_id: None,
                    focused_pane_key: Some("ghost".to_string()),
                    layout: PersistedLayoutNode::Split {
                        direction: SplitDirection::Horizontal,
                        ratio: 99.0,
                        first: Box::new(PersistedLayoutNode::leaf(
                            "p1",
                            PersistedSessionRef::local(None),
                        )),
                        second: Box::new(PersistedLayoutNode::leaf(
                            "p2",
                            PersistedSessionRef::local(None),
                        )),
                    },
                }],
                tab_groups: Vec::new(),
                active_tab_id: Some("missing-tab".to_string()),
                closed_tabs: closed,
            }],
        };

        let clean = dirty.sanitized(2);
        assert_eq!(clean.active_window_id.as_deref(), Some("w1"));
        let w = &clean.windows[0];
        assert!(w.bounds.is_none());
        assert_eq!(w.active_tab_id.as_deref(), Some("t1"));
        assert!(w.tabs[0].focused_pane_key.is_none());
        match &w.tabs[0].layout {
            PersistedLayoutNode::Split { ratio, .. } => assert_eq!(*ratio, LayoutNode::MAX_RATIO),
            PersistedLayoutNode::Leaf { .. } => panic!("expected split"),
        }
        assert_eq!(w.closed_tabs.len(), 2);
        assert_eq!(w.closed_tabs[0].tab.id, "closed-3");
        assert_eq!(w.closed_tabs[1].tab.id, "closed-4");
    }

    #[test]
    fn workspace_settings_scrollback_defaults_and_clamping_are_backward_compatible() {
        // Legacy [workspace] table lacking scrollback keys deserializes cleanly with safe defaults.
        let legacy: WorkspaceSettings = toml::from_str(
            r"
            restore_workspace = true
            restore_window_bounds = false
            max_closed_tab_history = 50
            ",
        )
        .unwrap();
        assert!(legacy.restore_workspace);
        assert!(!legacy.restore_window_bounds);
        assert_eq!(legacy.max_closed_tab_history, 50);
        assert!(!legacy.persist_scrollback);
        assert_eq!(
            legacy.scrollback_max_lines,
            WorkspaceSettings::DEFAULT_SCROLLBACK_MAX_LINES
        );
        assert!(!legacy.encrypt_scrollback);

        let extreme = WorkspaceSettings {
            persist_scrollback: true,
            scrollback_max_lines: 5,
            encrypt_scrollback: true,
            ..WorkspaceSettings::default()
        }
        .clamped();
        assert_eq!(
            extreme.scrollback_max_lines,
            WorkspaceSettings::MIN_SCROLLBACK_MAX_LINES
        );

        let huge = WorkspaceSettings {
            scrollback_max_lines: 9_999_999,
            ..WorkspaceSettings::default()
        }
        .clamped();
        assert_eq!(
            huge.scrollback_max_lines,
            WorkspaceSettings::MAX_SCROLLBACK_MAX_LINES
        );
    }
}
