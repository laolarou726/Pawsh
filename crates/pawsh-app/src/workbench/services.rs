//! Core workbench service providers (TerminalSessionInspector, SettingsSnapshotProvider,
//! KeybindingsSnapshotProvider), state fingerprinting, row highlighters, motion/visual
//! effects resolution, update badges, and cursor CWD heuristics.

use super::state::{CoreSessionMeta, CoreState};
use super::titlebar;
use crate::terminal_pane::effects::TerminalVisualEffects;
use crate::updater::UpdateStatus;
use parking_lot::RwLock;
use pawsh_config::{AppConfig, KeybindingConflict, KeybindingsConfig};
use pawsh_core::{
    ConnectionState, HighlightSpan, LayoutNode, MinimapSnapshot, NoticeLevel, RowHighlighter,
    SearchMatchSnapshot, SearchQuery, SessionId, SessionScrollMetrics, SessionTarget,
};
use pawsh_plugin_api::{
    InlineRowHighlighterService, KeybindingsSnapshotProvider, PluginHost, SettingsSnapshotProvider,
    TerminalSessionInspector,
};
use pawsh_term::worker::SessionWorkerHandle;
use pawsh_ui::{MotionPolicy, UiExtensionRegistry};
use rustc_hash::FxHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

/// Thread-safe Core implementation of [`TerminalSessionInspector`] registered in
/// [`pawsh_plugin_api::ServiceRegistry`] so `pawsh.search` and `pawsh.minimap` inspect live
/// terminal engines without coupling `pawsh-plugin-api` or plugins to `pawsh-term`.
pub(super) struct WorkbenchSessionInspector {
    pub(super) workers: Arc<RwLock<HashMap<SessionId, SessionWorkerHandle>>>,
    pub(super) active_highlighter: Arc<RwLock<Option<Arc<dyn RowHighlighter>>>>,
}

impl TerminalSessionInspector for WorkbenchSessionInspector {
    fn scroll_metrics(&self, session_id: SessionId) -> Option<SessionScrollMetrics> {
        let handle = self.workers.read().get(&session_id)?.clone();
        Some(handle.scroll_metrics())
    }

    fn sample_minimap(
        &self,
        session_id: SessionId,
        max_buckets: usize,
    ) -> Option<Arc<MinimapSnapshot>> {
        let handle = self.workers.read().get(&session_id)?.clone();
        let highlighter = self.active_highlighter.read().clone();
        Some(handle.sample_minimap_with_highlighter(max_buckets, highlighter.as_deref()))
    }

    fn search_session(
        &self,
        session_id: SessionId,
        query: &SearchQuery,
        cancel: Arc<AtomicU64>,
        cancel_seq: u64,
    ) -> Option<SearchMatchSnapshot> {
        let handle = self.workers.read().get(&session_id)?.clone();
        handle.search_session(query, &cancel, cancel_seq)
    }

    fn clear_search_cache(&self, session_id: SessionId) {
        let handle = self.workers.read().get(&session_id).cloned();
        if let Some(handle) = handle {
            handle.clear_search_cache();
        }
    }

    fn selected_text(&self, session_id: SessionId) -> Option<String> {
        let handle = self.workers.read().get(&session_id)?.clone();
        handle.with_engine(|eng| eng.selected_text())
    }
}

/// Lazily serialized config snapshot backing [`WorkbenchSettingsSnapshotProvider`] so startup
/// and routine local saves pay zero `AppConfig -> toml::Table` serialization cost when cloud sync
/// is inactive.
pub(super) struct LazySettingsSnapshot {
    revision: u64,
    config: AppConfig,
    cached_table: Option<toml::Table>,
}

impl LazySettingsSnapshot {
    pub(super) fn new(config: AppConfig) -> Self {
        Self {
            revision: 0,
            config,
            cached_table: None,
        }
    }

    pub(super) fn update_lazy(&mut self, config: AppConfig) -> u64 {
        self.revision = self.revision.saturating_add(1);
        self.config = config;
        self.cached_table = None;
        self.revision
    }

    pub(super) fn update_with_table(&mut self, config: AppConfig, table: toml::Table) -> u64 {
        self.revision = self.revision.saturating_add(1);
        self.config = config;
        self.cached_table = Some(table);
        self.revision
    }
}

/// Thread-safe Core implementation of [`SettingsSnapshotProvider`] registered in
/// [`pawsh_plugin_api::ServiceRegistry`] so `pawsh.cloud_sync` reads current serialized settings
/// from background Tokio tasks without blocking GPUI or coupling `pawsh-plugin-api` to `pawsh-config`.
pub(super) struct WorkbenchSettingsSnapshotProvider {
    pub(super) snapshot: Arc<RwLock<LazySettingsSnapshot>>,
    pub(super) config_root: PathBuf,
}

impl SettingsSnapshotProvider for WorkbenchSettingsSnapshotProvider {
    fn current_config_table(&self) -> (u64, toml::Table) {
        {
            let guard = self.snapshot.read();
            if let Some(ref table) = guard.cached_table {
                return (guard.revision, table.clone());
            }
        }
        let mut guard = self.snapshot.write();
        let rev = guard.revision;
        if let Some(ref table) = guard.cached_table {
            return (rev, table.clone());
        }
        let table = config_to_toml_table(&guard.config);
        guard.cached_table = Some(table.clone());
        (rev, table)
    }

    fn config_root(&self) -> PathBuf {
        self.config_root.clone()
    }
}

/// Thread-safe Core implementation of [`KeybindingsSnapshotProvider`] registered in
/// [`pawsh_plugin_api::ServiceRegistry`] so `pawsh.shortcuts_hud` and command palettes
/// reflect live user `[keybindings]` overrides and conflict badges.
pub(super) struct WorkbenchKeybindingsSnapshotProvider {
    pub(super) snapshot: Arc<RwLock<(KeybindingsConfig, Vec<KeybindingConflict>)>>,
}

impl KeybindingsSnapshotProvider for WorkbenchKeybindingsSnapshotProvider {
    fn current_overrides(&self) -> KeybindingsConfig {
        self.snapshot.read().0.clone()
    }

    fn active_conflicts(&self) -> Vec<KeybindingConflict> {
        self.snapshot.read().1.clone()
    }
}

pub(super) fn config_to_toml_table(config: &AppConfig) -> toml::Table {
    match toml::Value::try_from(config.clamped()) {
        Ok(toml::Value::Table(tbl)) => tbl,
        _ => toml::Table::new(),
    }
}

fn hash_toml_value(value: &toml::Value, hasher: &mut FxHasher) {
    std::mem::discriminant(value).hash(hasher);
    match value {
        toml::Value::String(s) => s.hash(hasher),
        toml::Value::Integer(i) => i.hash(hasher),
        toml::Value::Float(f) => f.to_bits().hash(hasher),
        toml::Value::Boolean(b) => b.hash(hasher),
        toml::Value::Datetime(dt) => dt.to_string().hash(hasher),
        toml::Value::Array(items) => {
            items.len().hash(hasher);
            for item in items {
                hash_toml_value(item, hasher);
            }
        }
        toml::Value::Table(tbl) => {
            tbl.len().hash(hasher);
            for (k, v) in tbl {
                k.hash(hasher);
                hash_toml_value(v, hasher);
            }
        }
    }
}

/// Computes a deterministic hash over sync-relevant `config.toml` sections (excluding machine-local
/// `[logging]`, `[update]`, and `[plugins.settings."pawsh.cloud_sync"]`) so cloud-sync metadata
/// updates and updater timestamp writes never trigger recursive auto-sync loops.
///
/// Walks the existing `toml::Table` directly without cloning or re-serializing to a TOML string.
pub(super) fn sync_relevant_config_hash(table: &toml::Table) -> u64 {
    let mut hasher = FxHasher::default();
    for (k, v) in table {
        if k == "logging" || k == "update" {
            continue;
        }
        k.hash(&mut hasher);
        if k == "window"
            && let Some(win_tbl) = v.as_table()
        {
            0x7769_6e64_u32.hash(&mut hasher);
            for (wk, wv) in win_tbl {
                if matches!(
                    wk.as_str(),
                    "remembered_width" | "remembered_height" | "remembered_maximized"
                ) {
                    continue;
                }
                wk.hash(&mut hasher);
                hash_toml_value(wv, &mut hasher);
            }
        } else if k == "plugins"
            && let Some(plugins_tbl) = v.as_table()
        {
            0x706c_7567_u32.hash(&mut hasher);
            for (pk, pv) in plugins_tbl {
                pk.hash(&mut hasher);
                if (pk == "settings" || pk == "enabled")
                    && let Some(sub) = pv.as_table()
                {
                    0x7375_6231_u32.hash(&mut hasher);
                    for (sk, sv) in sub {
                        if sk == "pawsh.cloud_sync" {
                            continue;
                        }
                        sk.hash(&mut hasher);
                        hash_toml_value(sv, &mut hasher);
                    }
                } else {
                    hash_toml_value(pv, &mut hasher);
                }
            }
        } else {
            hash_toml_value(v, &mut hasher);
        }
    }
    hasher.finish()
}

fn hash_connection_state(state: &ConnectionState, hasher: &mut FxHasher) {
    std::mem::discriminant(state).hash(hasher);
    match state {
        ConnectionState::Connecting
        | ConnectionState::Authenticating
        | ConnectionState::Connected => {}
        ConnectionState::Reconnecting { attempt } => attempt.hash(hasher),
        ConnectionState::Disconnected { reason } => reason.hash(hasher),
        ConnectionState::Failed { error } => error.hash(hasher),
    }
}

fn hash_json_value(value: &serde_json::Value, hasher: &mut FxHasher) {
    std::mem::discriminant(value).hash(hasher);
    match value {
        serde_json::Value::Null => {}
        serde_json::Value::Bool(b) => b.hash(hasher),
        serde_json::Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                0u8.hash(hasher);
                u.hash(hasher);
            } else if let Some(i) = n.as_i64() {
                1u8.hash(hasher);
                i.hash(hasher);
            } else if let Some(f) = n.as_f64() {
                2u8.hash(hasher);
                f.to_bits().hash(hasher);
            }
        }
        serde_json::Value::String(s) => s.hash(hasher),
        serde_json::Value::Array(items) => {
            items.len().hash(hasher);
            for item in items {
                hash_json_value(item, hasher);
            }
        }
        serde_json::Value::Object(map) => {
            map.len().hash(hasher);
            for (k, v) in map {
                k.hash(hasher);
                hash_json_value(v, hasher);
            }
        }
    }
}

fn hash_layout_leaves(
    node: &LayoutNode,
    sessions: &HashMap<SessionId, CoreSessionMeta>,
    hasher: &mut FxHasher,
) {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => {
            pane_id.hash(hasher);
            session_id.hash(hasher);
            if let Some(meta) = sessions.get(session_id) {
                1u8.hash(hasher);
                meta.title.hash(hasher);
                meta.running_command.hash(hasher);
                hash_connection_state(&meta.connection_state, hasher);
                meta.size.cols.hash(hasher);
                meta.size.rows.hash(hasher);
                meta.target.transport_id.hash(hasher);
                meta.target.icon_path.hash(hasher);
                meta.target.color_tag.hash(hasher);
                meta.target.subtitle.hash(hasher);
            } else {
                0u8.hash(hasher);
            }
        }
        LayoutNode::Split { first, second, .. } => {
            hash_layout_leaves(first, sessions, hasher);
            hash_layout_leaves(second, sessions, hasher);
        }
    }
}

pub(super) fn compute_active_session_fingerprint(state: &CoreState) -> u64 {
    let mut hasher = FxHasher::default();
    state.active_tab.hash(&mut hasher);
    state
        .config
        .terminal
        .show_running_command_in_title
        .hash(&mut hasher);
    if let Some(meta) = state.active_session_meta() {
        1u8.hash(&mut hasher);
        meta.id.hash(&mut hasher);
        meta.title.hash(&mut hasher);
        meta.running_command.hash(&mut hasher);
        hash_connection_state(&meta.connection_state, &mut hasher);
        meta.size.cols.hash(&mut hasher);
        meta.size.rows.hash(&mut hasher);
        meta.size.cell_width_px.hash(&mut hasher);
        meta.size.cell_height_px.hash(&mut hasher);
        meta.target.transport_id.hash(&mut hasher);
        meta.target.label.hash(&mut hasher);
        meta.target.subtitle.hash(&mut hasher);
        meta.target.icon_path.hash(&mut hasher);
        meta.target.color_tag.hash(&mut hasher);
        meta.target.env_tag.hash(&mut hasher);
        hash_json_value(&meta.target.payload, &mut hasher);
    } else {
        0u8.hash(&mut hasher);
    }
    hasher.finish()
}

pub(super) fn compute_workspace_summaries_fingerprint(state: &CoreState) -> u64 {
    let mut hasher = FxHasher::default();
    state.active_tab.hash(&mut hasher);
    state
        .config
        .terminal
        .show_running_command_in_title
        .hash(&mut hasher);
    state.tabs.len().hash(&mut hasher);
    for tab in &state.tabs {
        tab.id.hash(&mut hasher);
        tab.title.hash(&mut hasher);
        tab.custom_title.hash(&mut hasher);
        tab.custom_color.hash(&mut hasher);
        tab.focused_pane.hash(&mut hasher);
        if let Some(pv) = &tab.plugin_view {
            1u8.hash(&mut hasher);
            pv.plugin_id.hash(&mut hasher);
            pv.icon_path.hash(&mut hasher);
            pv.bound_session.hash(&mut hasher);
            if let Some(sid) = pv.bound_session
                && let Some(meta) = state.sessions.get(&sid)
            {
                hash_connection_state(&meta.connection_state, &mut hasher);
            }
        } else {
            0u8.hash(&mut hasher);
            tab.layout.pane_count().hash(&mut hasher);
            hash_layout_leaves(&tab.layout, &state.sessions, &mut hasher);
        }
    }
    hasher.finish()
}

/// Snapshot payload kept mounted inside [`PawshWorkbench::notice_slot`] while a session
/// notice toast animates in and smoothly exits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct NoticeToastItem {
    pub(super) seq: u64,
    pub(super) message: String,
    pub(super) level: NoticeLevel,
}

pub(super) fn resolve_titlebar_update_badge(
    update_snap: &crate::updater::UpdateSnapshot,
    update_settings: &pawsh_config::UpdateSettings,
) -> Option<titlebar::TitlebarUpdateBadge> {
    if !update_snap.is_auto_updater_enabled() {
        return None;
    }
    match &update_snap.status {
        UpdateStatus::Available(rel) if !update_settings.is_version_skipped(&rel.version) => {
            Some(titlebar::TitlebarUpdateBadge {
                label: format!("v{}", rel.version),
                ready_to_install: false,
                downloading: false,
            })
        }
        UpdateStatus::Downloading {
            downloaded_bytes,
            total_bytes,
            ..
        } => {
            let pct = total_bytes.filter(|&t| t > 0).map_or(0, |t| {
                let clamped = u128::from((*downloaded_bytes).min(t));
                let denom = u128::from(t);
                u32::try_from((clamped * 100 + denom / 2) / denom).unwrap_or(100)
            });
            Some(titlebar::TitlebarUpdateBadge {
                label: format!("{pct}%"),
                ready_to_install: false,
                downloading: true,
            })
        }
        UpdateStatus::ReadyToInstall(prep) => Some(titlebar::TitlebarUpdateBadge {
            label: format!("v{}", prep.release.version),
            ready_to_install: true,
            downloading: false,
        }),
        _ => None,
    }
}

/// Resolves the runtime [`MotionPolicy`] from active UI plugins, live OS reduced-motion state,
/// and Core's `[ui].reduce_motion` accessibility fallback override.
///
/// - Core `Some(true)` forces [`MotionPolicy::instant()`] regardless of plugin settings.
/// - Core `Some(false)` ignores the OS reduced-motion flag when querying plugins (while still
///   respecting explicit plugin `Off` / `AlwaysReduce` or pure Core `--no-default-features`).
/// - Core `None` forwards `os_reduce_motion` directly to `ui_extensions.resolve_motion_policy_for`.
#[must_use]
pub fn resolve_workbench_motion_policy(
    ui_extensions: &UiExtensionRegistry,
    os_reduce_motion: bool,
    config_reduce_motion: Option<bool>,
) -> MotionPolicy {
    if config_reduce_motion == Some(true) {
        return MotionPolicy::instant();
    }
    let effective_os_reduce = match config_reduce_motion {
        Some(false) => false,
        Some(true) => true,
        None => os_reduce_motion,
    };
    ui_extensions.resolve_motion_policy_for(effective_os_reduce)
}

/// Resolves Core's plugin-free [`TerminalVisualEffects`] from `pawsh.window_effects`'s
/// [`WindowEffectsDescriptorHandle`] in [`ServiceRegistry`] (zero overhead when absent or inactive).
#[cfg(feature = "plugin-window-effects")]
pub(super) fn resolve_visual_effects_from_host(plugin_host: &PluginHost) -> TerminalVisualEffects {
    use crate::terminal_pane::effects::{
        ShaderEffectsSpec, ShaderPresetKind, WallpaperEffectsSpec, WallpaperFitMode,
    };
    use pawsh_plugin_window_effects::{
        BackgroundFitMode, VisualShaderPreset, WindowEffectsDescriptorHandle,
    };

    let Some(handle) = plugin_host
        .services()
        .get::<WindowEffectsDescriptorHandle>()
    else {
        return TerminalVisualEffects::default();
    };
    let desc = handle.snapshot();
    if !desc.active {
        return TerminalVisualEffects::default();
    }

    let wallpaper = if desc.background.enabled
        && desc.background.file_exists
        && let Some(path) = desc.background.path
    {
        let fit = match desc.background.fit {
            BackgroundFitMode::Cover => WallpaperFitMode::Cover,
            BackgroundFitMode::Contain => WallpaperFitMode::Contain,
            BackgroundFitMode::Fill => WallpaperFitMode::Fill,
            BackgroundFitMode::Tile => WallpaperFitMode::Tile,
            BackgroundFitMode::Center => WallpaperFitMode::Center,
        };
        Some(WallpaperEffectsSpec {
            path,
            fit,
            opacity: desc.background.opacity,
            blur_radius: desc.background.blur_radius,
            tint_rgb: desc.background.tint_rgb,
            tint_opacity: desc.background.tint_opacity,
        })
    } else {
        None
    };

    let shader = if desc.shader.enabled {
        let preset = match desc.shader.preset {
            VisualShaderPreset::None => ShaderPresetKind::None,
            VisualShaderPreset::SubtleCrt => ShaderPresetKind::SubtleCrt,
            VisualShaderPreset::SoftBloom => ShaderPresetKind::SoftBloom,
            VisualShaderPreset::CursorTrail => ShaderPresetKind::CursorTrail,
        };
        Some(ShaderEffectsSpec {
            preset,
            intensity: desc.shader.intensity,
            scanline_opacity: desc.shader.scanline_opacity,
            vignette_strength: desc.shader.vignette_strength,
            bloom_radius_px: desc.shader.bloom_radius_px,
            bloom_strength: desc.shader.bloom_strength,
            cursor_trail_decay_ms: desc.shader.cursor_trail_decay_ms,
            cursor_trail_opacity: desc.shader.cursor_trail_opacity,
        })
    } else {
        None
    };

    TerminalVisualEffects { wallpaper, shader }
}

#[cfg(not(feature = "plugin-window-effects"))]
pub(super) fn resolve_visual_effects_from_host(_plugin_host: &PluginHost) -> TerminalVisualEffects {
    TerminalVisualEffects::default()
}

/// Combines multiple active [`RowHighlighter`] providers (e.g. `pawsh.highlighter`,
/// `pawsh.triggers` inline highlights, and optional external WASM/Lua plugins).
///
/// Only allocated when 2+ highlighters are active; a single active highlighter is returned
/// directly with zero indirection overhead.
struct CompositeRowHighlighter {
    highlighters: Vec<Arc<dyn RowHighlighter>>,
}

impl RowHighlighter for CompositeRowHighlighter {
    fn revision(&self) -> u64 {
        self.highlighters
            .iter()
            .enumerate()
            .fold(0u64, |acc, (idx, hl)| {
                let shift = u32::try_from((idx * 17) % 64).unwrap_or(0);
                acc.wrapping_add(hl.revision().rotate_left(shift))
            })
    }

    fn is_enabled(&self) -> bool {
        self.highlighters.iter().any(|hl| hl.is_enabled())
    }

    fn highlight_row(&self, row_text: &str, col_map: Option<&[u16]>, out: &mut Vec<HighlightSpan>) {
        for hl in &self.highlighters {
            if hl.is_enabled() {
                hl.highlight_row(row_text, col_map, out);
            }
        }
    }
}

pub(super) fn resolve_effective_row_highlighter(
    ui_extensions: &UiExtensionRegistry,
    plugin_host: &PluginHost,
) -> Option<Arc<dyn RowHighlighter>> {
    let mut highlighters: Vec<Arc<dyn RowHighlighter>> = Vec::with_capacity(3);
    if let Some(builtin) = ui_extensions.provide_row_highlighter() {
        highlighters.push(builtin);
    }
    if let Some(inline_svc) = plugin_host.services().get::<InlineRowHighlighterService>() {
        let hl = inline_svc.highlighter();
        if hl.is_enabled() {
            highlighters.push(hl);
        }
    }
    #[cfg(feature = "external-plugins")]
    if let Some(ext) = plugin_host
        .services()
        .get::<pawsh_plugin_runtime::ExternalPluginHost>()
        .map(|h| h.row_highlighter())
        .filter(|hl| hl.is_enabled())
    {
        highlighters.push(ext);
    }

    match highlighters.len() {
        0 => None,
        1 => highlighters.into_iter().next(),
        _ => Some(Arc::new(CompositeRowHighlighter { highlighters })),
    }
}

#[inline]
pub(super) fn is_posix_cwd(path: &str) -> bool {
    let trimmed = path.trim();
    trimmed == "~" || trimmed.starts_with("~/") || trimmed.starts_with('/')
}

pub(super) fn is_wsl_shell_program(program: Option<&str>, subtitle: Option<&str>) -> bool {
    if let Some(sub) = subtitle {
        let lower = sub.trim().to_ascii_lowercase();
        if lower == "wsl"
            || lower.starts_with("wsl ")
            || lower.starts_with("wsl·")
            || lower.starts_with("wsl:")
            || lower.starts_with("wsl-")
            || lower.starts_with("wsl2")
        {
            return true;
        }
    }
    let Some(prog) = program else {
        return false;
    };
    let trimmed = prog.trim().trim_matches('"');
    let basename = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    basename.eq_ignore_ascii_case("wsl") || basename.eq_ignore_ascii_case("wsl.exe")
}

pub(super) fn local_target_program(target: &SessionTarget) -> Option<Arc<str>> {
    if !target.is_local() {
        return None;
    }
    target
        .payload
        .get("program")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(Arc::from)
}

pub(super) fn default_local_home_cwd() -> Option<Arc<str>> {
    static LOCAL_HOME_CWD: std::sync::OnceLock<Option<Arc<str>>> = std::sync::OnceLock::new();
    LOCAL_HOME_CWD
        .get_or_init(|| {
            dirs::home_dir()
                .map(|p| p.to_string_lossy().into_owned())
                .filter(|s| !s.is_empty())
                .map(Arc::from)
        })
        .clone()
}

pub(super) struct CursorCwdInputs<'a> {
    pub(super) is_local: bool,
    pub(super) is_wsl_profile: bool,
    pub(super) in_nested_remote_command: bool,
    pub(super) osc_cwd: Option<&'a Arc<str>>,
    pub(super) os_cwd: Option<Arc<str>>,
    pub(super) prompt_cwd_hint: Option<Arc<str>>,
    pub(super) meta_cwd: Option<&'a str>,
    pub(super) home_cwd: Option<Arc<str>>,
}

pub(super) fn resolve_active_cursor_cwd(inputs: CursorCwdInputs<'_>) -> Option<Arc<str>> {
    let remote_posix_hint = inputs
        .prompt_cwd_hint
        .as_ref()
        .filter(|h| is_posix_cwd(h))
        .cloned();
    if inputs.is_local {
        inputs
            .osc_cwd
            .cloned()
            .or(inputs.os_cwd)
            .or(inputs.prompt_cwd_hint)
            .or_else(|| {
                inputs
                    .meta_cwd
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(Arc::from)
            })
            .or(inputs.home_cwd)
    } else if inputs.in_nested_remote_command {
        // Never leak the outer local (or WSL) shell's CWD into an interactive
        // `ssh`/`wsl`/`docker exec`/`kubectl exec` session.
        remote_posix_hint
    } else if inputs.is_wsl_profile {
        // WSL profile running Linux inside Windows: accept POSIX OSC CWD or POSIX prompt hint,
        // never leaking Windows host paths (`C:\...`) or Windows home dir.
        inputs
            .osc_cwd
            .filter(|c| is_posix_cwd(c))
            .cloned()
            .or(remote_posix_hint)
    } else {
        // Native remote transport (SSH/mosh/etc.): prefer OSC 7/9;9/1337 CWD, falling back to
        // a validated POSIX prompt CWD hint when OSC CWD is absent.
        inputs.osc_cwd.cloned().or(remote_posix_hint)
    }
}
