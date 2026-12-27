//! State, configuration, sanitization, deduplication, ordering, and UI message model for
//! `pawsh.quick_launch` (OS taskbar / dock right-click quick-launch history).

use pawsh_config::{normalize_workspace_folder_path, workspace_folder_comparison_key};
use pawsh_core::{LOCAL_TRANSPORT_ID, LocalShellConfig, SessionId, SessionTarget, truncate_chars};
use pawsh_plugin_api::{LaunchConfigService, LaunchConfigSource, LaunchConfigSummary};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Current schema version for `<config_root>/quick_launch_history.json`.
pub const HISTORY_SCHEMA_VERSION: u32 = 1;

/// Minimum allowed OS menu history limit.
pub const MIN_MENU_ITEMS: usize = 3;

/// Maximum allowed OS menu history limit.
pub const MAX_MENU_ITEMS: usize = 20;

/// Default number of history entries published to the OS taskbar / dock menu.
pub const DEFAULT_MENU_ITEMS: usize = 10;

/// Preset choices offered in the Settings segmented selector.
pub const MAX_ITEMS_PRESETS: [usize; 5] = [5, 8, 10, 15, 20];

/// Maximum number of unpinned history entries retained on disk.
pub const MAX_STORED_UNPINNED: usize = 50;

/// Defensive cap on pinned history entries retained on disk.
pub const MAX_STORED_PINNED: usize = 32;

/// Defensive cap on remembered OS-dismissed IDs.
pub const MAX_DISMISSED_IDS: usize = 128;

/// Maximum length of a single OS menu entry label (prevents wide Windows/macOS/Linux menus).
pub const MAX_DISPLAY_LABEL_CHARS: usize = 68;

/// Maximum length of an OS menu tooltip/description string (Win32 `INFOTIPSIZE` safe margin).
pub const MAX_DESCRIPTION_CHARS: usize = 200;

const fn default_true() -> bool {
    true
}

const fn default_max_items() -> usize {
    DEFAULT_MENU_ITEMS
}

const fn default_schema_version() -> u32 {
    HISTORY_SCHEMA_VERSION
}

/// How clicking a quick-launch history item in the OS taskbar / dock menu opens the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuickLaunchOpenBehavior {
    /// Open as a new tab in the active/running Pawsh window (or launch directly if closed).
    #[default]
    ReuseWindow,
    /// Always open a dedicated new Pawsh window initialized with the session target.
    NewWindow,
}

impl QuickLaunchOpenBehavior {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::ReuseWindow => 0,
            Self::NewWindow => 1,
        }
    }

    #[must_use]
    pub const fn from_index(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::ReuseWindow),
            1 => Some(Self::NewWindow),
            _ => None,
        }
    }
}

/// Persisted plugin configuration stored under `[plugins.settings."pawsh.quick_launch"]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickLaunchConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_max_items")]
    pub max_items: usize,
    #[serde(default)]
    pub open_behavior: QuickLaunchOpenBehavior,
    #[serde(default = "default_true")]
    pub track_local_dirs: bool,
    #[serde(default = "default_true")]
    pub track_ssh_hosts: bool,
    #[serde(default = "default_true")]
    pub track_other_transports: bool,
    #[serde(default = "default_true")]
    pub show_quick_tasks: bool,
    #[serde(default = "default_true")]
    pub show_launch_configs: bool,
}

impl Default for QuickLaunchConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_items: DEFAULT_MENU_ITEMS,
            open_behavior: QuickLaunchOpenBehavior::ReuseWindow,
            track_local_dirs: true,
            track_ssh_hosts: true,
            track_other_transports: true,
            show_quick_tasks: true,
            show_launch_configs: true,
        }
    }
}

impl QuickLaunchConfig {
    /// Parses settings from the plugin's TOML value, falling back to sanitized defaults.
    #[must_use]
    pub fn from_toml(raw: Option<&toml::Value>) -> Self {
        let parsed = raw
            .and_then(|v| v.clone().try_into::<Self>().ok())
            .unwrap_or_default();
        parsed.clamped()
    }

    /// Serializes settings into a TOML value for `HostAction::SavePluginConfig`.
    #[must_use]
    pub fn to_toml(&self) -> toml::Value {
        toml::Value::try_from(self.clamped())
            .unwrap_or_else(|_| toml::Value::Table(toml::Table::new()))
    }

    /// Returns a clamped copy with numeric fields strictly within valid bounds.
    #[must_use]
    pub fn clamped(&self) -> Self {
        Self {
            enabled: self.enabled,
            max_items: self.max_items.clamp(MIN_MENU_ITEMS, MAX_MENU_ITEMS),
            open_behavior: self.open_behavior,
            track_local_dirs: self.track_local_dirs,
            track_ssh_hosts: self.track_ssh_hosts,
            track_other_transports: self.track_other_transports,
            show_quick_tasks: self.show_quick_tasks,
            show_launch_configs: self.show_launch_configs,
        }
    }

    /// Returns `true` when sessions using `transport_id` should be recorded in quick-launch history.
    #[must_use]
    pub fn tracks_transport(&self, transport_id: &str) -> bool {
        if !self.enabled {
            return false;
        }
        match transport_id {
            LOCAL_TRANSPORT_ID => self.track_local_dirs,
            "ssh" => self.track_ssh_hosts,
            _ => self.track_other_transports,
        }
    }
}

/// Single persisted quick-launch history entry (local directory/profile or remote session).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickLaunchEntry {
    /// Deterministic 16-character lowercase hex identifier derived from `dedupe_key`.
    pub id: String,
    /// Canonical deduplication key (transport + normalized path/host/payload identity).
    pub dedupe_key: String,
    /// Primary display label (e.g. `"Pawsh"`, `"Prod Web"`, `"nginx"`).
    pub title: String,
    /// Secondary subtitle / tooltip (e.g. `"E:\\GitHub\\Pawsh"`, `"deploy@10.0.1.42:2222"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Transport scheme (`"local"`, `"ssh"`, `"docker"`, `"serial"`, etc.).
    pub transport_id: String,
    /// Sanitized [`SessionTarget`] reconstructed without any secret fields.
    pub target: SessionTarget,
    /// User-pinned entry anchored in the top section of the OS right-click menu.
    #[serde(default)]
    pub pinned: bool,
    /// Unix epoch milliseconds when this entry was pinned (preserves stable pinned slot order).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_at_epoch_ms: Option<u64>,
    /// Unix epoch milliseconds when this entry was most recently opened or visited.
    #[serde(default)]
    pub last_opened_epoch_ms: u64,
    /// Total number of recorded openings.
    #[serde(default)]
    pub launch_count: u32,
}

impl QuickLaunchEntry {
    /// Returns the local directory path if this entry targets a local working directory.
    #[must_use]
    pub fn local_dir_path(&self) -> Option<PathBuf> {
        if self.transport_id != LOCAL_TRANSPORT_ID {
            return None;
        }
        self.target
            .as_local_config()
            .and_then(|cfg| cfg.working_dir)
            .filter(|p| !p.as_os_str().is_empty())
    }

    /// Computes a concise menu title disambiguated against sibling entries that share the same
    /// base `title` (e.g. two folders named `app` in different parent paths).
    #[must_use]
    pub fn os_menu_title(&self, disambiguate: bool, home_dir: Option<&Path>) -> String {
        let base = sanitize_single_line(&self.title);
        if !disambiguate {
            return truncate_chars(&base, MAX_DISPLAY_LABEL_CHARS);
        }
        if let Some(sub) = self.compact_subtitle(home_dir)
            && !sub.eq_ignore_ascii_case(&base)
        {
            return truncate_chars(&format!("{base} — {sub}"), MAX_DISPLAY_LABEL_CHARS);
        }
        truncate_chars(&base, MAX_DISPLAY_LABEL_CHARS)
    }

    /// Computes a rich single-line label suited for flat OS menus without separate tooltips
    /// (macOS Dock Menu and Linux `.desktop` actions).
    #[must_use]
    pub fn os_flat_menu_label(&self, home_dir: Option<&Path>) -> String {
        let base = sanitize_single_line(&self.title);
        if let Some(sub) = self.compact_subtitle(home_dir)
            && !sub.eq_ignore_ascii_case(&base)
        {
            return truncate_chars(&format!("{base} — {sub}"), MAX_DISPLAY_LABEL_CHARS);
        }
        truncate_chars(&base, MAX_DISPLAY_LABEL_CHARS)
    }

    /// Computes a tooltip / description string (Windows Jump List `IShellLinkW::SetDescription`).
    #[must_use]
    pub fn os_description(&self) -> String {
        let raw = if let Some(ref sub) = self.subtitle
            && !sub.trim().is_empty()
        {
            if self.transport_id == LOCAL_TRANSPORT_ID {
                sub.clone()
            } else {
                format!("{} · {sub}", transport_badge_label(&self.transport_id))
            }
        } else if self.transport_id == LOCAL_TRANSPORT_ID {
            self.title.clone()
        } else {
            format!(
                "{} · {}",
                transport_badge_label(&self.transport_id),
                self.title
            )
        };
        truncate_chars(&sanitize_single_line(&raw), MAX_DESCRIPTION_CHARS)
    }

    /// Compact subtitle replacing the user's home directory prefix with `~`.
    #[must_use]
    pub fn compact_subtitle(&self, home_dir: Option<&Path>) -> Option<String> {
        let raw = self.subtitle.as_deref()?.trim();
        if raw.is_empty() {
            return None;
        }
        if self.transport_id == LOCAL_TRANSPORT_ID
            && let Some(home) = home_dir
            && let Some(home_norm) = normalize_workspace_folder_path(&home.to_string_lossy())
        {
            let raw_key = workspace_folder_comparison_key(raw);
            let home_key = workspace_folder_comparison_key(&home_norm);
            if raw_key == home_key {
                return Some("~".to_string());
            }
            let home_len = home_norm.len();
            if raw_key.starts_with(&home_key)
                && raw.is_char_boundary(home_len)
                && raw[home_len..]
                    .chars()
                    .next()
                    .is_some_and(|c| c == '/' || c == '\\')
            {
                return Some(format!("~{}", &raw[home_len..]));
            }
        }
        Some(sanitize_single_line(raw))
    }
}

/// Top-level JSON document persisted to `<config_root>/quick_launch_history.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuickLaunchHistoryFile {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub entries: Vec<QuickLaunchEntry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dismissed_ids: Vec<String>,
}

impl Default for QuickLaunchHistoryFile {
    fn default() -> Self {
        Self {
            schema_version: HISTORY_SCHEMA_VERSION,
            entries: Vec::new(),
            dismissed_ids: Vec::new(),
        }
    }
}

impl QuickLaunchHistoryFile {
    /// Normalizes, deduplicates, strips invalid/empty entries, sorts (pinned first in pin order,
    /// then unpinned newest-first), and applies storage caps in place.
    pub fn normalize_in_place(&mut self) {
        self.schema_version = HISTORY_SCHEMA_VERSION;

        let mut deduped: HashMap<String, QuickLaunchEntry> =
            HashMap::with_capacity(self.entries.len());

        for mut entry in self.entries.drain(..) {
            let dedupe_key = entry.dedupe_key.trim().to_string();
            if dedupe_key.is_empty() || entry.transport_id.trim().is_empty() {
                continue;
            }
            entry.dedupe_key = dedupe_key;
            entry.id = compute_entry_id(&entry.dedupe_key);
            entry.target = sanitize_session_target(&entry.target);
            entry.title = sanitize_single_line(&entry.title);
            if entry.title.is_empty() {
                entry.title = sanitize_single_line(&entry.target.display_label());
            }
            if entry.title.is_empty() {
                entry.title.clone_from(&entry.transport_id);
            }
            entry.subtitle = entry
                .subtitle
                .as_deref()
                .map(sanitize_single_line)
                .filter(|s| !s.is_empty());
            if entry.pinned && entry.pinned_at_epoch_ms.is_none() {
                entry.pinned_at_epoch_ms = Some(entry.last_opened_epoch_ms);
            } else if !entry.pinned {
                entry.pinned_at_epoch_ms = None;
            }

            if let Some(existing) = deduped.get_mut(&entry.id) {
                let merged_pinned = existing.pinned || entry.pinned;
                let merged_pinned_at = if merged_pinned {
                    match (existing.pinned_at_epoch_ms, entry.pinned_at_epoch_ms) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => Some(
                            existing
                                .last_opened_epoch_ms
                                .max(entry.last_opened_epoch_ms),
                        ),
                    }
                } else {
                    None
                };
                let merged_count = existing.launch_count.max(entry.launch_count);
                if entry.last_opened_epoch_ms >= existing.last_opened_epoch_ms {
                    *existing = entry;
                }
                existing.pinned = merged_pinned;
                existing.pinned_at_epoch_ms = merged_pinned_at;
                existing.launch_count = merged_count;
            } else {
                deduped.insert(entry.id.clone(), entry);
            }
        }

        let mut pinned = Vec::new();
        let mut recent = Vec::new();
        for entry in deduped.into_values() {
            if entry.pinned {
                pinned.push(entry);
            } else {
                recent.push(entry);
            }
        }

        pinned.sort_by(|a, b| {
            let a_pin = a.pinned_at_epoch_ms.unwrap_or(a.last_opened_epoch_ms);
            let b_pin = b.pinned_at_epoch_ms.unwrap_or(b.last_opened_epoch_ms);
            a_pin.cmp(&b_pin).then_with(|| a.id.cmp(&b.id))
        });
        pinned.truncate(MAX_STORED_PINNED);

        recent.sort_by(|a, b| {
            b.last_opened_epoch_ms
                .cmp(&a.last_opened_epoch_ms)
                .then_with(|| b.launch_count.cmp(&a.launch_count))
                .then_with(|| a.id.cmp(&b.id))
        });
        recent.truncate(MAX_STORED_UNPINNED);

        self.entries.reserve(pinned.len() + recent.len());
        self.entries.extend(pinned);
        self.entries.extend(recent);

        // Deduplicate and bound `dismissed_ids`.
        let mut seen_dismissed = HashSet::new();
        self.dismissed_ids.retain(|id| {
            let valid = is_valid_entry_id(id);
            valid && seen_dismissed.insert(id.clone())
        });
        if self.dismissed_ids.len() > MAX_DISMISSED_IDS {
            let keep_from = self.dismissed_ids.len() - MAX_DISMISSED_IDS;
            self.dismissed_ids.drain(..keep_from);
        }
    }

    /// Merges another process/window's persisted snapshot into `self` without losing entries.
    pub fn merge_from(&mut self, other: &Self, explicitly_removed: &HashSet<String>) {
        for entry in &other.entries {
            if explicitly_removed.contains(&entry.id) {
                continue;
            }
            if !self.entries.iter().any(|e| e.id == entry.id) {
                self.entries.push(entry.clone());
            } else if let Some(existing) = self.entries.iter_mut().find(|e| e.id == entry.id) {
                if entry.last_opened_epoch_ms > existing.last_opened_epoch_ms {
                    existing.last_opened_epoch_ms = entry.last_opened_epoch_ms;
                    existing.title.clone_from(&entry.title);
                    existing.subtitle.clone_from(&entry.subtitle);
                    existing.target = entry.target.clone();
                }
                existing.launch_count = existing.launch_count.max(entry.launch_count);
            }
        }
        for dismissed in &other.dismissed_ids {
            if !self.entries.iter().any(|e| e.id == *dismissed)
                && !self.dismissed_ids.iter().any(|d| d == dismissed)
            {
                self.dismissed_ids.push(dismissed.clone());
            }
        }
        self.normalize_in_place();
    }
}

/// Active OS integration backend kind detected at runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PlatformMenuBackend {
    WindowsJumpList,
    MacOsDockMenu,
    LinuxDesktopQuicklist,
    LinuxFlatpakReadOnly,
}

/// Sanitized launch configuration descriptor published into OS Jump Lists / Dock menus / Linux quicklists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchConfigMenuItem {
    pub name: String,
    pub description: String,
    pub tab_count: usize,
    pub pane_count: usize,
    pub repo_root: Option<PathBuf>,
    pub is_repo_workspace: bool,
    pub trusted: bool,
}

impl LaunchConfigMenuItem {
    #[must_use]
    pub fn from_summary(summary: &LaunchConfigSummary) -> Option<Self> {
        let name = sanitize_launch_config_cli_name(&summary.name)?;
        let repo_root = match summary.repo_root.as_ref() {
            Some(root) => {
                let raw = root.to_string_lossy();
                if raw.trim().is_empty() || raw.chars().any(char::is_control) {
                    return None;
                }
                Some(root.clone())
            }
            None => None,
        };
        Some(Self {
            name,
            description: sanitize_single_line(&summary.description),
            tab_count: summary.tab_count,
            pane_count: summary.pane_count,
            repo_root,
            is_repo_workspace: matches!(summary.source, LaunchConfigSource::RepoWorkspace),
            trusted: summary.trusted,
        })
    }

    #[must_use]
    pub fn os_menu_label(&self) -> String {
        truncate_chars(&sanitize_single_line(&self.name), MAX_DISPLAY_LABEL_CHARS)
    }
}

/// Sanitizes a launch config name before passing it as a CLI argument (`pawsh cli launch <name>`),
/// stripping control characters (`\0`, `\r`, `\n`, tabs, etc.) and rejecting empty names.
#[must_use]
pub fn sanitize_launch_config_cli_name(raw: &str) -> Option<String> {
    let cleaned = sanitize_single_line(raw);
    (!cleaned.is_empty()).then_some(cleaned)
}

/// Shared synchronized state owned by `pawsh.quick_launch`.
pub struct QuickLaunchState {
    pub active: bool,
    pub config: QuickLaunchConfig,
    pub config_root: Option<PathBuf>,
    pub history: QuickLaunchHistoryFile,
    /// Active live sessions remembered so OSC 7 CWD changes inherit the session's local profile.
    pub live_sessions: HashMap<SessionId, SessionTarget>,
    /// Decoupled Core launch-config service resolved from `ServiceRegistry` (cleared on deactivate).
    pub launch_configs_service: Option<Arc<dyn LaunchConfigService>>,
    /// Fingerprint of the last synced OS taskbar/dock menu to avoid redundant COM/disk writes.
    pub last_synced_fingerprint: Option<u64>,
    /// True after a manual or automatic OS sync succeeded in this session (drives UI badge).
    pub sync_feedback_ok: bool,
    /// Optional human-readable last OS sync error for diagnostics.
    pub last_sync_error: Option<String>,
    /// Current runtime OS backend classification.
    pub backend: PlatformMenuBackend,
}

impl fmt::Debug for QuickLaunchState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuickLaunchState")
            .field("active", &self.active)
            .field("config", &self.config)
            .field("config_root", &self.config_root)
            .field("history_len", &self.history.entries.len())
            .field("has_launch_service", &self.launch_configs_service.is_some())
            .field("backend", &self.backend)
            .finish_non_exhaustive()
    }
}

impl Default for QuickLaunchState {
    fn default() -> Self {
        Self {
            active: false,
            config: QuickLaunchConfig::default(),
            config_root: None,
            history: QuickLaunchHistoryFile::default(),
            live_sessions: HashMap::new(),
            launch_configs_service: None,
            last_synced_fingerprint: None,
            sync_feedback_ok: false,
            last_sync_error: None,
            backend: detect_platform_backend(),
        }
    }
}

impl QuickLaunchState {
    /// Initializes active state from plugin TOML config and `config_root`.
    pub fn activate_with(&mut self, raw_config: Option<&toml::Value>, config_root: PathBuf) {
        self.active = true;
        self.config = QuickLaunchConfig::from_toml(raw_config);
        self.config_root = Some(config_root);
        self.backend = detect_platform_backend();
        self.last_synced_fingerprint = None;
        self.last_sync_error = None;
    }

    /// Resets transient runtime tracking when deactivated.
    pub fn deactivate(&mut self) {
        self.active = false;
        self.live_sessions.clear();
        self.launch_configs_service = None;
        self.last_synced_fingerprint = None;
        self.sync_feedback_ok = false;
        self.last_sync_error = None;
    }

    /// Returns visible named launch configurations from Core's decoupled [`LaunchConfigService`]
    /// eligible for OS Jump Lists / Dock menus / Linux desktop quicklists.
    #[must_use]
    pub fn visible_launch_configs(&self) -> Vec<LaunchConfigMenuItem> {
        if !self.config.enabled || !self.config.show_launch_configs {
            return Vec::new();
        }
        let Some(ref svc) = self.launch_configs_service else {
            return Vec::new();
        };
        let limit = self.config.clamped().max_items;
        svc.list_configs()
            .iter()
            .filter_map(LaunchConfigMenuItem::from_summary)
            .take(limit)
            .collect()
    }

    /// Returns the ordered list of visible entries eligible for the OS taskbar / dock menu
    /// according to current source filters and `config.max_items`.
    #[must_use]
    pub fn visible_os_menu_entries(&self) -> Vec<QuickLaunchEntry> {
        if !self.config.enabled {
            return Vec::new();
        }
        let limit = self.config.clamped().max_items;
        let dismissed: HashSet<&str> = self
            .history
            .dismissed_ids
            .iter()
            .map(String::as_str)
            .collect();
        self.history
            .entries
            .iter()
            .filter(|entry| {
                self.config.tracks_transport(&entry.transport_id)
                    && !dismissed.contains(entry.id.as_str())
            })
            .take(limit)
            .cloned()
            .collect()
    }

    /// Records or updates a session opened event, returning `Some(entry)` when history changed.
    pub fn record_session_opened(
        &mut self,
        session_id: SessionId,
        target: &SessionTarget,
        now_ms: u64,
    ) -> Option<QuickLaunchEntry> {
        self.live_sessions.insert(session_id, target.clone());
        if !self.active || !self.config.tracks_transport(&target.transport_id) {
            return None;
        }
        let candidate = build_entry_from_target(target, now_ms)?;
        Some(self.upsert_entry(candidate))
    }

    /// Records a local working directory change reported via OSC 7 for `session_id`.
    pub fn record_local_cwd_updated(
        &mut self,
        session_id: SessionId,
        raw_cwd: &str,
        now_ms: u64,
    ) -> Option<QuickLaunchEntry> {
        if !self.active || !self.config.enabled || !self.config.track_local_dirs {
            return None;
        }
        let base_target = self.live_sessions.get(&session_id)?.clone();
        if !base_target.is_local() {
            return None;
        }
        let norm_dir = normalize_workspace_folder_path(raw_cwd)?;
        let dir_path = PathBuf::from(&norm_dir);
        if !is_plausible_local_dir_path(&norm_dir) {
            return None;
        }

        let mut cfg = base_target.as_local_config().unwrap_or_default();
        cfg.working_dir = Some(dir_path);
        let mut updated_target = SessionTarget::local(&cfg);
        updated_target.label.clone_from(&base_target.label);
        updated_target.subtitle.clone_from(&base_target.subtitle);
        updated_target.icon_path.clone_from(&base_target.icon_path);
        updated_target.color_tag.clone_from(&base_target.color_tag);
        updated_target.env_tag.clone_from(&base_target.env_tag);

        let candidate = build_entry_from_target(&updated_target, now_ms)?;
        Some(self.upsert_entry(candidate))
    }

    /// Forgets live tracking for a closed session (persisted history remains intact).
    pub fn forget_live_session(&mut self, session_id: SessionId) {
        self.live_sessions.remove(&session_id);
    }

    /// Inserts or refreshes `candidate`, clearing any prior OS dismissal if the user explicitly
    /// reopened this target.
    pub fn upsert_entry(&mut self, candidate: QuickLaunchEntry) -> QuickLaunchEntry {
        self.history.dismissed_ids.retain(|id| id != &candidate.id);
        if let Some(existing) = self
            .history
            .entries
            .iter_mut()
            .find(|e| e.id == candidate.id)
        {
            existing.title.clone_from(&candidate.title);
            existing.subtitle.clone_from(&candidate.subtitle);
            existing.target = candidate.target.clone();
            existing.last_opened_epoch_ms = existing
                .last_opened_epoch_ms
                .max(candidate.last_opened_epoch_ms);
            if candidate.last_opened_epoch_ms > 0 {
                existing.last_opened_epoch_ms = candidate.last_opened_epoch_ms;
            }
            existing.launch_count = existing.launch_count.saturating_add(1);
            let cloned = existing.clone();
            self.history.normalize_in_place();
            cloned
        } else {
            let cloned = candidate.clone();
            self.history.entries.push(candidate);
            self.history.normalize_in_place();
            cloned
        }
    }

    /// Finds an entry by its opaque CLI/menu ID.
    #[must_use]
    pub fn find_entry(&self, entry_id: &str) -> Option<&QuickLaunchEntry> {
        let trimmed = entry_id.trim();
        self.history.entries.iter().find(|e| e.id == trimmed)
    }

    /// Touches an existing entry when launched from quick-launch and returns its `SessionTarget`.
    pub fn mark_launched(&mut self, entry_id: &str, now_ms: u64) -> Option<SessionTarget> {
        let trimmed = entry_id.trim();
        let entry = self.history.entries.iter_mut().find(|e| e.id == trimmed)?;
        entry.last_opened_epoch_ms = now_ms;
        entry.launch_count = entry.launch_count.saturating_add(1);
        let target = entry.target.clone();
        self.history.normalize_in_place();
        Some(target)
    }

    /// Toggles pinned status for `entry_id`, returning `Some(new_pinned)` if found.
    pub fn toggle_pin(&mut self, entry_id: &str, now_ms: u64) -> Option<bool> {
        let entry = self.history.entries.iter_mut().find(|e| e.id == entry_id)?;
        let next = !entry.pinned;
        entry.pinned = next;
        entry.pinned_at_epoch_ms = next.then_some(now_ms);
        self.history.normalize_in_place();
        Some(next)
    }

    /// Removes `entry_id` from history, returning `true` if removed.
    pub fn remove_entry(&mut self, entry_id: &str) -> bool {
        let before = self.history.entries.len();
        self.history.entries.retain(|e| e.id != entry_id);
        self.history.entries.len() != before
    }

    /// Applies IDs dismissed by the user directly in the Windows Taskbar Jump List
    /// ("Remove from this list"), returning `true` if any entries changed.
    pub fn apply_os_dismissals(&mut self, dismissed_ids: &[String]) -> bool {
        let mut changed = false;
        for id in dismissed_ids {
            if !is_valid_entry_id(id) {
                continue;
            }
            let before = self.history.entries.len();
            self.history.entries.retain(|e| e.id != *id);
            if self.history.entries.len() != before {
                changed = true;
            }
            if !self.history.dismissed_ids.iter().any(|d| d == id) {
                self.history.dismissed_ids.push(id.clone());
                changed = true;
            }
        }
        if changed {
            self.history.normalize_in_place();
        }
        changed
    }

    /// Clears all entries (and remembered OS dismissals).
    pub fn clear_history(&mut self) {
        self.history.entries.clear();
        self.history.dismissed_ids.clear();
    }
}

/// Plugin-private UI messages dispatched from the Settings tab via `HostAction::plugin_message`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickLaunchMessage {
    SetEnabled(bool),
    SetOpenBehavior(QuickLaunchOpenBehavior),
    SetMaxItems(usize),
    SetShowQuickTasks(bool),
    SetShowLaunchConfigs(bool),
    SetTrackLocalDirs(bool),
    SetTrackSshHosts(bool),
    SetTrackOtherTransports(bool),
    OpenEntry(String),
    TogglePinEntry(String),
    RemoveEntry(String),
    ClearHistory,
    SyncNow,
    ResetDefaults,
}

/// Detects the current platform's native taskbar/dock menu backend.
#[must_use]
pub fn detect_platform_backend() -> PlatformMenuBackend {
    #[cfg(target_os = "windows")]
    {
        PlatformMenuBackend::WindowsJumpList
    }
    #[cfg(target_os = "macos")]
    {
        PlatformMenuBackend::MacOsDockMenu
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if std::env::var_os("FLATPAK_ID").is_some() {
            PlatformMenuBackend::LinuxFlatpakReadOnly
        } else {
            PlatformMenuBackend::LinuxDesktopQuicklist
        }
    }
}

/// Computes a deterministic 16-character lowercase hex ID from `dedupe_key` via 64-bit FNV-1a.
#[must_use]
pub fn compute_entry_id(dedupe_key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in dedupe_key.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Returns `true` when `id` is a valid 16-char lowercase hexadecimal quick-launch entry ID.
#[must_use]
pub fn is_valid_entry_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Builds a [`QuickLaunchEntry`] from a [`SessionTarget`], returning `None` for generic blank
/// local shells that have no working directory yet.
#[must_use]
pub fn build_entry_from_target(target: &SessionTarget, now_ms: u64) -> Option<QuickLaunchEntry> {
    let sanitized = sanitize_session_target(target);
    if sanitized.is_local() {
        let local_cfg = sanitized.as_local_config().unwrap_or_default();
        let raw_dir = local_cfg.working_dir.as_ref()?.to_string_lossy();
        let norm_dir = normalize_workspace_folder_path(&raw_dir)?;
        if !is_plausible_local_dir_path(&norm_dir) {
            return None;
        }

        let mut clean_cfg = local_cfg;
        clean_cfg.working_dir = Some(PathBuf::from(&norm_dir));
        let mut final_target = SessionTarget::local(&clean_cfg);
        final_target.label.clone_from(&sanitized.label);
        final_target.subtitle.clone_from(&sanitized.subtitle);
        final_target.icon_path.clone_from(&sanitized.icon_path);
        final_target.color_tag.clone_from(&sanitized.color_tag);
        final_target.env_tag.clone_from(&sanitized.env_tag);

        let folder_name = folder_display_name(&norm_dir);
        let prog_key = clean_cfg
            .program
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_default(|p| {
                if cfg!(windows) {
                    p.to_ascii_lowercase()
                } else {
                    p.to_string()
                }
            });
        let path_key = workspace_folder_comparison_key(&norm_dir);
        let dedupe_key = if prog_key.is_empty() && clean_cfg.args.is_empty() {
            format!("local:{path_key}")
        } else {
            format!(
                "local:{prog_key}:{}:{path_key}",
                clean_cfg.args.join("\u{1f}")
            )
        };
        let id = compute_entry_id(&dedupe_key);

        return Some(QuickLaunchEntry {
            id,
            dedupe_key,
            title: folder_name,
            subtitle: Some(norm_dir),
            transport_id: LOCAL_TRANSPORT_ID.to_string(),
            target: final_target,
            pinned: false,
            pinned_at_epoch_ms: None,
            last_opened_epoch_ms: now_ms,
            launch_count: 1,
        });
    }

    let transport = sanitized.transport_id.trim().to_ascii_lowercase();
    if transport.is_empty() {
        return None;
    }
    let title = sanitize_single_line(&sanitized.display_label());
    if title.is_empty() {
        return None;
    }
    let subtitle = sanitized
        .subtitle
        .as_deref()
        .map(sanitize_single_line)
        .filter(|s| !s.is_empty());

    let dedupe_key = build_remote_dedupe_key(&transport, &sanitized);
    let id = compute_entry_id(&dedupe_key);
    Some(QuickLaunchEntry {
        id,
        dedupe_key,
        title,
        subtitle,
        transport_id: transport,
        target: sanitized,
        pinned: false,
        pinned_at_epoch_ms: None,
        last_opened_epoch_ms: now_ms,
        launch_count: 1,
    })
}

/// Builds a local directory [`QuickLaunchEntry`] directly from a normalized path string (used when
/// seeding initial history from Core's `recent_workspaces.json`).
#[must_use]
pub fn build_local_folder_entry(
    raw_path: &str,
    pinned: bool,
    last_opened_epoch_ms: u64,
    pinned_at_epoch_ms: Option<u64>,
) -> Option<QuickLaunchEntry> {
    let norm = normalize_workspace_folder_path(raw_path)?;
    if !is_plausible_local_dir_path(&norm) {
        return None;
    }
    let cfg = LocalShellConfig {
        working_dir: Some(PathBuf::from(&norm)),
        ..LocalShellConfig::default()
    };
    let target = SessionTarget::local(&cfg);
    let mut entry = build_entry_from_target(&target, last_opened_epoch_ms)?;
    entry.pinned = pinned;
    entry.pinned_at_epoch_ms = if pinned {
        pinned_at_epoch_ms.or(Some(last_opened_epoch_ms))
    } else {
        None
    };
    Some(entry)
}

fn build_remote_dedupe_key(transport: &str, target: &SessionTarget) -> String {
    if transport == "ssh"
        && let Some(obj) = target.payload.as_object()
    {
        let host = obj
            .get("host")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let port = obj
            .get("port")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(22);
        let user = obj
            .get("username")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        let profile_id = obj
            .get("id")
            .or_else(|| obj.get("profile_id"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim();
        if !host.is_empty() {
            return if profile_id.is_empty() {
                format!("ssh:{user}@{host}:{port}")
            } else {
                format!("ssh:{profile_id}:{user}@{host}:{port}")
            };
        }
    }

    let sub = target.subtitle.as_deref().unwrap_or("").trim();
    let payload_canon = canonical_json_fingerprint(&target.payload);
    format!(
        "{transport}:{}:{sub}:{payload_canon:016x}",
        target.label.trim().to_ascii_lowercase()
    )
}

fn canonical_json_fingerprint(value: &serde_json::Value) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash_json_canonical(value, &mut hash);
    hash
}

fn fnv1a_bytes(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn hash_json_canonical(value: &serde_json::Value, hash: &mut u64) {
    match value {
        serde_json::Value::Null => fnv1a_bytes(hash, b"N"),
        serde_json::Value::Bool(b) => fnv1a_bytes(hash, if *b { b"T" } else { b"F" }),
        serde_json::Value::Number(n) => {
            fnv1a_bytes(hash, b"#");
            fnv1a_bytes(hash, n.to_string().as_bytes());
        }
        serde_json::Value::String(s) => {
            fnv1a_bytes(hash, b"S");
            fnv1a_bytes(hash, s.as_bytes());
        }
        serde_json::Value::Array(items) => {
            fnv1a_bytes(hash, b"[");
            for item in items {
                hash_json_canonical(item, hash);
                fnv1a_bytes(hash, b",");
            }
            fnv1a_bytes(hash, b"]");
        }
        serde_json::Value::Object(map) => {
            fnv1a_bytes(hash, b"{");
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                fnv1a_bytes(hash, k.as_bytes());
                fnv1a_bytes(hash, b":");
                if let Some(v) = map.get(k) {
                    hash_json_canonical(v, hash);
                }
                fnv1a_bytes(hash, b",");
            }
            fnv1a_bytes(hash, b"}");
        }
    }
}

/// Strips any potentially sensitive keys (`password`, `passphrase`, `secret`, `token`, `api_key`,
/// `private_key`) recursively from a [`SessionTarget`] payload before persisting to disk.
#[must_use]
pub fn sanitize_session_target(target: &SessionTarget) -> SessionTarget {
    let mut clean = target.clone();
    sanitize_json_value(&mut clean.payload);
    clean
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    lower.contains("password")
        || lower.contains("passphrase")
        || lower.contains("secret")
        || lower.contains("api_key")
        || lower.contains("apikey")
        || lower.contains("private_key")
        || lower == "token"
        || lower.ends_with("_token")
}

fn sanitize_json_value(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(map) => {
            map.retain(|k, _| !is_sensitive_key(k));
            for v in map.values_mut() {
                sanitize_json_value(v);
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                sanitize_json_value(item);
            }
        }
        _ => {}
    }
}

/// Returns `true` when `norm_path` looks like an absolute local directory path (Windows drive,
/// UNC share, or POSIX root path).
#[must_use]
pub fn is_plausible_local_dir_path(norm_path: &str) -> bool {
    let bytes = norm_path.as_bytes();
    if norm_path.starts_with('/') {
        return true;
    }
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return true;
    }
    norm_path.starts_with(r"\\") && norm_path.len() > 2
}

/// Extracts a concise folder display name from a normalized path (`E:\GitHub\Pawsh` -> `"Pawsh"`).
#[must_use]
pub fn folder_display_name(norm_path: &str) -> String {
    let trimmed = norm_path.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return if norm_path.is_empty() {
            "/".to_string()
        } else {
            norm_path.to_string()
        };
    }
    if trimmed.len() == 2
        && trimmed.as_bytes()[0].is_ascii_alphabetic()
        && trimmed.as_bytes()[1] == b':'
    {
        return norm_path.to_string();
    }
    if let Some(pos) = trimmed.rfind(['/', '\\']) {
        let tail = &trimmed[pos + 1..];
        if !tail.is_empty() {
            return tail.to_string();
        }
    }
    trimmed.to_string()
}

/// Human-readable short badge label for a session transport ID.
#[must_use]
pub fn transport_badge_label(transport_id: &str) -> &'static str {
    match transport_id {
        LOCAL_TRANSPORT_ID => "Local",
        "ssh" => "SSH",
        "docker" => "Docker",
        "podman" => "Podman",
        "k8s" => "K8s",
        "serial" => "Serial",
        "mosh" => "Mosh",
        "telnet" => "Telnet",
        "tcp" => "TCP",
        "tmux-cc" => "tmux",
        "mux" => "Mux",
        _ => "Session",
    }
}

/// Strips control characters and collapses whitespace into a single clean line.
#[must_use]
pub fn sanitize_single_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_space = false;
    for ch in raw.chars() {
        if ch.is_control() || ch == '\r' || ch == '\n' || ch == '\t' {
            if !out.is_empty() && !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = ch == ' ';
        }
    }
    out.trim().to_string()
}

/// Identifies titles that appear more than once across `entries` so OS menus can disambiguate them.
#[must_use]
pub fn duplicate_title_set(entries: &[QuickLaunchEntry]) -> HashSet<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for entry in entries {
        *counts
            .entry(entry.title.trim().to_ascii_lowercase())
            .or_insert(0) += 1;
    }
    counts
        .into_iter()
        .filter_map(|(k, n)| (n > 1).then_some(k))
        .collect()
}

/// Computes a deterministic fingerprint of the effective OS menu state so identical sync requests
/// short-circuit with zero COM/AppKit/filesystem overhead.
#[must_use]
pub fn compute_menu_fingerprint(
    config: &QuickLaunchConfig,
    locale_code: &str,
    entries: &[QuickLaunchEntry],
) -> u64 {
    compute_menu_fingerprint_with_launch_configs(config, locale_code, entries, &[])
}

/// Computes a deterministic fingerprint incorporating both history entries and published launch configs.
#[must_use]
pub fn compute_menu_fingerprint_with_launch_configs(
    config: &QuickLaunchConfig,
    locale_code: &str,
    entries: &[QuickLaunchEntry],
    launch_configs: &[LaunchConfigMenuItem],
) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    fnv1a_bytes(&mut hash, &[u8::from(config.enabled)]);
    fnv1a_bytes(&mut hash, &[u8::from(config.show_quick_tasks)]);
    fnv1a_bytes(&mut hash, &[u8::from(config.show_launch_configs)]);
    fnv1a_bytes(
        &mut hash,
        &[u8::try_from(config.open_behavior.index()).unwrap_or(0)],
    );
    fnv1a_bytes(&mut hash, &(config.max_items as u64).to_le_bytes());
    fnv1a_bytes(&mut hash, locale_code.as_bytes());
    fnv1a_bytes(&mut hash, b"|");
    for entry in entries {
        fnv1a_bytes(&mut hash, entry.id.as_bytes());
        fnv1a_bytes(&mut hash, b":");
        fnv1a_bytes(&mut hash, entry.title.as_bytes());
        fnv1a_bytes(&mut hash, b":");
        if let Some(ref sub) = entry.subtitle {
            fnv1a_bytes(&mut hash, sub.as_bytes());
        }
        fnv1a_bytes(&mut hash, &[u8::from(entry.pinned)]);
        fnv1a_bytes(&mut hash, b";");
    }
    fnv1a_bytes(&mut hash, b"#LC#");
    for cfg in launch_configs {
        fnv1a_bytes(&mut hash, cfg.name.as_bytes());
        fnv1a_bytes(&mut hash, b":");
        fnv1a_bytes(&mut hash, cfg.description.as_bytes());
        fnv1a_bytes(&mut hash, b":");
        if let Some(ref root) = cfg.repo_root {
            fnv1a_bytes(&mut hash, root.to_string_lossy().as_bytes());
        }
        fnv1a_bytes(&mut hash, &(cfg.tab_count as u64).to_le_bytes());
        fnv1a_bytes(&mut hash, &(cfg.pane_count as u64).to_le_bytes());
        fnv1a_bytes(&mut hash, &[u8::from(cfg.is_repo_workspace)]);
        fnv1a_bytes(&mut hash, b";");
    }
    hash
}
