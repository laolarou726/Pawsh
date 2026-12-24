//! Workspace state snapshot/restoration (`workspace.json`) and closed-tab history helpers (`P0.6`).
//!
//! Converts live [`CoreState`] tabs, recursive [`LayoutNode`] split trees, tracked OSC 7 local
//! working directories, SSH/custom targets, and optional `pawsh.tabs` organization metadata into
//! Wave 1 [`WorkspaceState`] / [`PersistedWindowState`] / [`ClosedTabEntry`] structs and back.

use crate::cli::sanitize_cli_cwd_arg;
use crate::workbench::state::{CoreSessionMeta, CoreState, WorkspaceTab};
use gpui_kit::{Bounds, Pixels, Window, point, px, size};
use pawsh_config::{
    ClosedTabEntry, PersistedLayoutNode, PersistedSessionRef, PersistedTab, PersistedTabGroup,
    PersistedWindowState, WindowBoundsState, normalize_workspace_folder_path,
};
use pawsh_core::{
    LayoutNode, LocalShellConfig, PaneId, SessionId, SessionTarget, TabId, TerminalSize,
};
use pawsh_plugin_api::TabOrgSnapshot;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Current Unix timestamp in milliseconds (monotonic fallback `0`).
pub fn unix_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Captures GPUI window bounds into [`WindowBoundsState`].
pub fn persisted_bounds_from_window(window: &Window) -> WindowBoundsState {
    let b = window.bounds();
    WindowBoundsState {
        x: f32::from(b.origin.x),
        y: f32::from(b.origin.y),
        width: f32::from(b.size.width).max(720.0),
        height: f32::from(b.size.height).max(480.0),
        maximized: window.is_maximized(),
        fullscreen: window.is_fullscreen(),
        display_id: None,
    }
}

/// Converts [`WindowBoundsState`] back into GPUI `Bounds<Pixels>` with safe minimum clamps.
pub fn gpui_bounds_from_persisted(b: &WindowBoundsState) -> Bounds<Pixels> {
    let w = if b.width.is_finite() {
        b.width.clamp(720.0, 7680.0)
    } else {
        1240.0
    };
    let h = if b.height.is_finite() {
        b.height.clamp(480.0, 4320.0)
    } else {
        780.0
    };
    let x = if b.x.is_finite() {
        b.x.clamp(-3840.0, 7680.0)
    } else {
        100.0
    };
    let y = if b.y.is_finite() {
        b.y.clamp(-2160.0, 4320.0)
    } else {
        80.0
    };
    Bounds::new(point(px(x), px(y)), size(px(w), px(h)))
}

fn shell_program_basename_lower(program: Option<&str>) -> Option<String> {
    let raw = program?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(
        raw.rsplit(['\\', '/'])
            .next()
            .unwrap_or(raw)
            .to_ascii_lowercase(),
    )
}

/// Removes shell-specific directory-override arguments (such as `wsl.exe --cd ~` or
/// `pwsh.exe -WorkingDirectory <dir>`) when an explicit working directory is applied to a
/// local shell target.
fn strip_conflicting_shell_cwd_args(program: Option<&str>, args: &mut Vec<String>) {
    let Some(base) = shell_program_basename_lower(program) else {
        return;
    };

    if matches!(base.as_str(), "wsl" | "wsl.exe") {
        let mut cleaned = Vec::with_capacity(args.len());
        let mut iter = std::mem::take(args).into_iter();
        while let Some(arg) = iter.next() {
            if arg.eq_ignore_ascii_case("--cd") {
                let _ = iter.next();
                continue;
            }
            if let Some((flag, _)) = arg.split_once('=')
                && flag.eq_ignore_ascii_case("--cd")
            {
                continue;
            }
            cleaned.push(arg);
        }
        *args = cleaned;
        return;
    }

    if matches!(
        base.as_str(),
        "pwsh" | "pwsh.exe" | "powershell" | "powershell.exe"
    ) {
        let mut cleaned = Vec::with_capacity(args.len());
        let mut iter = std::mem::take(args).into_iter();
        while let Some(arg) = iter.next() {
            if arg.eq_ignore_ascii_case("-workingdirectory") || arg.eq_ignore_ascii_case("-wd") {
                let _ = iter.next();
                continue;
            }
            if let Some((flag, _)) = arg.split_once(':')
                && (flag.eq_ignore_ascii_case("-workingdirectory")
                    || flag.eq_ignore_ascii_case("-wd"))
            {
                continue;
            }
            cleaned.push(arg);
        }
        *args = cleaned;
    }
}

/// Sanitizes, validates, and resolves an existing working directory path without leaving
/// Windows extended-length verbatim prefixes (`\\?\`) that break `cmd.exe`, PowerShell, WSL,
/// and Git Bash.
pub fn resolve_existing_cwd_dir(raw: &Path) -> Option<PathBuf> {
    let candidate = raw
        .to_str()
        .and_then(sanitize_cli_cwd_arg)
        .unwrap_or_else(|| raw.to_path_buf());
    if !candidate.is_dir() {
        return None;
    }
    let canonical = candidate.canonicalize().unwrap_or(candidate);
    if let Some(norm) = normalize_workspace_folder_path(&canonical.to_string_lossy()) {
        let clean = PathBuf::from(norm);
        if clean.is_dir() {
            return Some(clean);
        }
    }
    Some(canonical)
}

/// Applies an optional initial working directory onto a local [`SessionTarget`].
///
/// Validates that `cwd` is an existing directory when `verify_exists` is `true`, strips Windows
/// verbatim `\\?\` prefixes, and removes conflicting profile CWD flags (e.g. `wsl.exe --cd ~`).
pub fn apply_cwd_to_local_target(
    target: &SessionTarget,
    cwd: &Path,
    verify_exists: bool,
) -> SessionTarget {
    if !target.is_local() {
        return target.clone();
    }
    let resolved_cwd = if verify_exists {
        let Some(clean) = resolve_existing_cwd_dir(cwd) else {
            tracing::warn!(
                path = %cwd.display(),
                "requested initial working directory does not exist; falling back to default shell directory"
            );
            return target.clone();
        };
        clean
    } else {
        let sanitized = cwd
            .to_str()
            .and_then(sanitize_cli_cwd_arg)
            .unwrap_or_else(|| cwd.to_path_buf());
        normalize_workspace_folder_path(&sanitized.to_string_lossy())
            .map_or(sanitized, PathBuf::from)
    };
    let mut cfg: LocalShellConfig = target.as_local_config().unwrap_or_default();
    strip_conflicting_shell_cwd_args(cfg.program.as_deref(), &mut cfg.args);
    cfg.working_dir = Some(resolved_cwd);
    let mut next = SessionTarget::local(&cfg);
    next.label.clone_from(&target.label);
    next.subtitle.clone_from(&target.subtitle);
    next.icon_path.clone_from(&target.icon_path);
    next.color_tag.clone_from(&target.color_tag);
    next.env_tag.clone_from(&target.env_tag);
    next
}

/// Captures a single live session into a serializable [`PersistedSessionRef`].
pub fn persist_session_ref(meta: &CoreSessionMeta) -> PersistedSessionRef {
    if meta.target.is_local() {
        let local_cfg = meta.target.as_local_config().unwrap_or_default();
        let cwd = meta
            .cwd
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or(local_cfg.working_dir);
        PersistedSessionRef::Local {
            profile_id: meta.target.subtitle.clone(),
            program: local_cfg.program,
            args: local_cfg.args,
            cwd,
        }
    } else {
        PersistedSessionRef::Target {
            target: meta.target.clone(),
            cwd: meta.cwd.clone(),
        }
    }
}

/// Recursively serializes a live [`LayoutNode`] into a [`PersistedLayoutNode`].
pub fn persist_layout_node<S: std::hash::BuildHasher>(
    node: &LayoutNode,
    sessions: &HashMap<SessionId, CoreSessionMeta, S>,
) -> PersistedLayoutNode {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } => {
            let (title, session_ref) = sessions.get(session_id).map_or_else(
                || (None, PersistedSessionRef::local(None)),
                |meta| (Some(meta.title.clone()), persist_session_ref(meta)),
            );
            PersistedLayoutNode::Leaf {
                pane_key: format!("pane-{}", pane_id.as_u64()),
                title,
                session: session_ref,
            }
        }
        LayoutNode::Split {
            direction,
            ratio,
            first,
            second,
        } => PersistedLayoutNode::split(
            *direction,
            *ratio,
            persist_layout_node(first, sessions),
            persist_layout_node(second, sessions),
        ),
    }
}

/// Captures a single live terminal [`WorkspaceTab`] into a [`PersistedTab`].
/// Returns `None` for plugin-contributed non-terminal tabs.
pub fn persist_workspace_tab<S: std::hash::BuildHasher>(
    tab: &WorkspaceTab,
    sessions: &HashMap<SessionId, CoreSessionMeta, S>,
    tab_org: Option<&TabOrgSnapshot>,
) -> Option<PersistedTab> {
    if tab.is_plugin_view() {
        return None;
    }
    let pinned = tab_org.is_some_and(|org| org.pinned_tabs.contains(&tab.id));
    let group_id = tab_org.and_then(|org| {
        org.groups
            .iter()
            .find(|g| g.tab_ids.contains(&tab.id))
            .map(|g| g.id.to_string())
    });
    Some(PersistedTab {
        id: format!("tab-{}", tab.id.as_u64()),
        title: tab.custom_title.clone().or_else(|| Some(tab.title.clone())),
        color: tab.custom_color.clone(),
        pinned,
        group_id,
        focused_pane_key: Some(format!("pane-{}", tab.focused_pane.as_u64())),
        layout: persist_layout_node(&tab.layout, sessions),
    })
}

/// Captures a closed terminal tab into a [`ClosedTabEntry`] for Reopen Closed Tab history.
pub fn capture_closed_tab_entry<S: std::hash::BuildHasher>(
    tab: &WorkspaceTab,
    original_index: usize,
    sessions: &HashMap<SessionId, CoreSessionMeta, S>,
    tab_org: Option<&TabOrgSnapshot>,
) -> Option<ClosedTabEntry> {
    let persisted = persist_workspace_tab(tab, sessions, tab_org)?;
    Some(ClosedTabEntry {
        tab: persisted,
        original_index,
        closed_at_epoch_ms: unix_epoch_ms(),
    })
}

/// Captures the full live window state into [`PersistedWindowState`].
pub fn capture_window_snapshot(
    state: &CoreState,
    bounds: Option<WindowBoundsState>,
    tab_org: Option<&TabOrgSnapshot>,
) -> PersistedWindowState {
    let mut tabs = Vec::with_capacity(state.tabs.len());
    let mut active_tab_id = None;

    for tab in &state.tabs {
        if let Some(ptab) = persist_workspace_tab(tab, &state.sessions, tab_org) {
            if tab.id == state.active_tab {
                active_tab_id = Some(ptab.id.clone());
            }
            tabs.push(ptab);
        }
    }

    let tab_groups = tab_org.map_or_default(|org| {
        org.groups
            .iter()
            .map(|g| PersistedTabGroup {
                id: g.id.to_string(),
                name: g.name.clone(),
                color: g.color.clone(),
                collapsed: g.collapsed,
            })
            .collect()
    });

    let max_hist = state.config.workspace.clamped().max_closed_tab_history;
    let mut closed_tabs = state.closed_tabs.clone();
    if closed_tabs.len() > max_hist {
        let excess = closed_tabs.len() - max_hist;
        closed_tabs.drain(..excess);
    }

    PersistedWindowState {
        id: format!("win-{}", state.window_id.as_u64()),
        bounds,
        tabs,
        tab_groups,
        active_tab_id,
        closed_tabs,
    }
}

/// Resolves a [`PersistedSessionRef`] back into a live [`SessionTarget`].
pub fn restore_session_target(
    session: &PersistedSessionRef,
    default_local: &SessionTarget,
    verify_cwd_exists: bool,
) -> (SessionTarget, Option<String>) {
    match session {
        PersistedSessionRef::Local {
            profile_id,
            program,
            args,
            cwd,
        } => {
            let mut target = if program.is_some() || !args.is_empty() {
                let mut cfg = default_local.as_local_config().unwrap_or_default();
                if let Some(prog) = program {
                    cfg.program = Some(prog.clone());
                }
                if !args.is_empty() {
                    cfg.args.clone_from(args);
                }
                let mut t = SessionTarget::local(&cfg);
                if let Some(pid) = profile_id {
                    t.subtitle = Some(pid.clone());
                }
                t
            } else {
                default_local.clone()
            };
            let cwd_str = cwd.as_ref().map(|p| p.to_string_lossy().into_owned());
            if let Some(dir) = cwd {
                target = apply_cwd_to_local_target(&target, dir, verify_cwd_exists);
            }
            (target, cwd_str)
        }
        PersistedSessionRef::Target { target, cwd } => {
            let mut restored = target.clone();
            if restored.is_local()
                && let Some(cwd_str) = cwd.as_deref()
                && !cwd_str.trim().is_empty()
            {
                restored =
                    apply_cwd_to_local_target(&restored, Path::new(cwd_str), verify_cwd_exists);
            }
            (restored, cwd.clone())
        }
        PersistedSessionRef::Ssh {
            profile_id,
            host,
            port,
            username,
            remote_cwd,
        } => {
            let label = username.as_deref().map_or_else(
                || host.clone(),
                |u| {
                    if u.is_empty() {
                        host.clone()
                    } else {
                        format!("{u}@{host}")
                    }
                },
            );
            let payload = serde_json::json!({
                "profile_id": profile_id,
                "host": host,
                "port": port,
                "username": username,
            });
            let target = SessionTarget::custom("ssh", label, &payload)
                .unwrap_or_else(|_| default_local.clone());
            (target, remote_cwd.clone())
        }
    }
}

/// Reconstructed pane leaf descriptor ready for `PawshWorkbench` to spawn or mount.
#[derive(Clone, Debug)]
pub struct RestoredPaneSpec {
    pub pane_key: String,
    pub pane_id: PaneId,
    pub session_id: SessionId,
    pub target: SessionTarget,
    pub initial_cwd: Option<String>,
    pub initial_meta: CoreSessionMeta,
}

/// Rebuilds a live [`WorkspaceTab`] and all leaf [`RestoredPaneSpec`]s from a [`PersistedTab`].
pub fn restore_workspace_tab(
    persisted: &PersistedTab,
    default_local: &SessionTarget,
    initial_size: TerminalSize,
    verify_cwd_exists: bool,
) -> (WorkspaceTab, Vec<RestoredPaneSpec>) {
    let mut panes = Vec::new();
    let layout = rebuild_layout_node(
        &persisted.layout,
        default_local,
        initial_size,
        verify_cwd_exists,
        &mut panes,
    );

    let focused_pane = persisted
        .focused_pane_key
        .as_deref()
        .and_then(|key| panes.iter().find(|p| p.pane_key == key).map(|p| p.pane_id))
        .or_else(|| panes.first().map(|p| p.pane_id))
        .unwrap_or_default();

    let fallback_title = panes
        .first()
        .map_or_else(|| "Shell".to_string(), |p| p.initial_meta.title.clone());
    let title = persisted
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| fallback_title.clone(), ToString::to_string);
    let custom_title = persisted
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != fallback_title)
        .map(ToString::to_string);

    let tab = WorkspaceTab {
        id: TabId::new(),
        title,
        custom_title,
        custom_color: persisted.color.clone(),
        layout,
        focused_pane,
        plugin_view: None,
    };

    (tab, panes)
}

fn rebuild_layout_node(
    node: &PersistedLayoutNode,
    default_local: &SessionTarget,
    initial_size: TerminalSize,
    verify_cwd_exists: bool,
    out_panes: &mut Vec<RestoredPaneSpec>,
) -> LayoutNode {
    match node {
        PersistedLayoutNode::Leaf {
            pane_key,
            title,
            session,
        } => {
            let pane_id = PaneId::new();
            let session_id = SessionId::new();
            let (target, initial_cwd) =
                restore_session_target(session, default_local, verify_cwd_exists);
            let mut meta = CoreSessionMeta::new(session_id, target.clone(), initial_size);
            if let Some(t) = title.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                meta.title = t.to_string();
            }
            meta.cwd.clone_from(&initial_cwd);
            out_panes.push(RestoredPaneSpec {
                pane_key: pane_key.clone(),
                pane_id,
                session_id,
                target,
                initial_cwd,
                initial_meta: meta,
            });
            LayoutNode::Leaf {
                pane_id,
                session_id,
            }
        }
        PersistedLayoutNode::Split {
            direction,
            ratio,
            first,
            second,
        } => LayoutNode::Split {
            direction: *direction,
            ratio: ratio.clamp(LayoutNode::MIN_RATIO, LayoutNode::MAX_RATIO),
            first: Box::new(rebuild_layout_node(
                first,
                default_local,
                initial_size,
                verify_cwd_exists,
                out_panes,
            )),
            second: Box::new(rebuild_layout_node(
                second,
                default_local,
                initial_size,
                verify_cwd_exists,
                out_panes,
            )),
        },
    }
}

/// Pushes a closed tab entry onto `history`, enforcing `max_entries` (no-op when `max_entries == 0`).
pub fn push_closed_tab_history(
    history: &mut Vec<ClosedTabEntry>,
    entry: ClosedTabEntry,
    max_entries: usize,
) {
    if max_entries == 0 {
        history.clear();
        return;
    }
    history.push(entry);
    if history.len() > max_entries {
        let excess = history.len() - max_entries;
        history.drain(..excess);
    }
}

/// Validates, sanitizes, and resolves an explicit CLI working directory path.
pub fn resolve_cli_initial_cwd(raw: Option<&PathBuf>) -> Option<PathBuf> {
    let dir = raw?;
    if let Some(resolved) = resolve_existing_cwd_dir(dir) {
        Some(resolved)
    } else {
        tracing::warn!(
            path = %dir.display(),
            "CLI --cwd directory does not exist; ignoring"
        );
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_config::{AppConfig, ConfigStore, WORKSPACE_STATE_VERSION, WorkspaceState};
    use pawsh_core::SplitDirection;
    use pawsh_plugin_api::TabGroupSnapshot;

    #[test]
    fn workspace_snapshot_capture_save_load_and_restore_roundtrip() {
        let temp_dir =
            std::env::temp_dir().join(format!("pawsh-ws-roundtrip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&temp_dir);
        let store = ConfigStore::at_dir(&temp_dir);
        let (mut state, p1, s1) = CoreState::new(store.clone(), AppConfig::default(), false, None);

        // Give first local session an explicit tracked CWD
        if let Some(m) = state.sessions.get_mut(&s1) {
            m.title = "workspace".to_string();
            m.cwd = Some("/srv/project".to_string());
        }

        // Split first tab horizontally with an SSH target
        let ssh_target = SessionTarget::custom(
            "ssh",
            "prod-web-1",
            &serde_json::json!({ "host": "10.0.1.5", "port": 22, "user": "ops" }),
        )
        .unwrap()
        .with_env_tag("prod");
        let p2 = PaneId::new();
        let s2 = SessionId::new();
        let mut ssh_meta = CoreSessionMeta::new(s2, ssh_target, TerminalSize::default());
        ssh_meta.cwd = Some("/var/www".to_string());
        state.sessions.insert(s2, ssh_meta);
        assert!(
            state.tabs[0]
                .layout
                .split_pane(p1, SplitDirection::Horizontal, p2, s2)
        );
        state.tabs[0].focused_pane = p2;
        state.tabs[0].custom_title = Some("Deploy".to_string());
        state.tabs[0].custom_color = Some("#EF4444".to_string());
        let t1_id = state.tabs[0].id;

        let tab_org = TabOrgSnapshot {
            pinned_tabs: vec![t1_id],
            groups: vec![TabGroupSnapshot {
                id: 7,
                name: "Ops".to_string(),
                color: "#3B82F6".to_string(),
                collapsed: false,
                tab_ids: vec![t1_id],
            }],
            unread_tabs: Vec::new(),
            unread_sessions: Vec::new(),
        };

        let bounds = WindowBoundsState {
            x: 120.0,
            y: 80.0,
            width: 1400.0,
            height: 900.0,
            maximized: false,
            fullscreen: false,
            display_id: None,
        };
        let win_snap = capture_window_snapshot(&state, Some(bounds), Some(&tab_org));
        let ws = WorkspaceState {
            schema_version: WORKSPACE_STATE_VERSION,
            saved_at_epoch_ms: unix_epoch_ms(),
            active_window_id: Some(win_snap.id.clone()),
            windows: vec![win_snap],
        };
        store
            .save_workspace_state(&ws)
            .expect("save workspace.json");

        let loaded = store
            .load_workspace_state()
            .expect("load workspace.json")
            .expect("workspace present");
        assert_eq!(loaded.windows.len(), 1);
        let restored_win = &loaded.windows[0];
        assert_eq!(restored_win.bounds, Some(bounds));
        assert_eq!(restored_win.tabs.len(), 1);
        assert_eq!(restored_win.tab_groups.len(), 1);
        assert_eq!(restored_win.tab_groups[0].name, "Ops");

        let ptab = &restored_win.tabs[0];
        assert!(ptab.pinned);
        assert_eq!(ptab.group_id.as_deref(), Some("7"));
        assert_eq!(ptab.title.as_deref(), Some("Deploy"));
        assert_eq!(ptab.color.as_deref(), Some("#EF4444"));

        let default_local = state.default_local_target();
        let (rebuilt_tab, rebuilt_panes) =
            restore_workspace_tab(ptab, &default_local, TerminalSize::default(), false);
        assert_eq!(rebuilt_tab.layout.pane_count(), 2);
        assert_eq!(rebuilt_panes.len(), 2);
        assert_eq!(rebuilt_tab.focused_pane, rebuilt_panes[1].pane_id);
        assert_eq!(
            rebuilt_panes[0]
                .target
                .as_local_config()
                .and_then(|c| c.working_dir),
            Some(PathBuf::from("/srv/project"))
        );
        assert_eq!(rebuilt_panes[1].target.transport_id, "ssh");
        assert_eq!(rebuilt_panes[1].target.env_tag.as_deref(), Some("prod"));
        assert_eq!(rebuilt_panes[1].initial_cwd.as_deref(), Some("/var/www"));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn closed_tab_history_caps_and_restores_in_lifo_order() {
        let mut history = Vec::new();
        for idx in 0..5 {
            let entry = ClosedTabEntry {
                tab: PersistedTab {
                    id: format!("tab-{idx}"),
                    title: Some(format!("Tab {idx}")),
                    color: None,
                    pinned: false,
                    group_id: None,
                    focused_pane_key: Some("pane-1".to_string()),
                    layout: PersistedLayoutNode::leaf("pane-1", PersistedSessionRef::local(None)),
                },
                original_index: idx,
                closed_at_epoch_ms: idx as u64,
            };
            push_closed_tab_history(&mut history, entry, 3);
        }

        assert_eq!(history.len(), 3);
        assert_eq!(history.pop().unwrap().tab.title.as_deref(), Some("Tab 4"));
        assert_eq!(history.pop().unwrap().tab.title.as_deref(), Some("Tab 3"));
        assert_eq!(history.pop().unwrap().tab.title.as_deref(), Some("Tab 2"));
        assert_eq!(history.len(), 0);
    }

    #[test]
    fn resolve_cli_initial_cwd_strips_verbatim_prefix_and_handles_wsl_and_pwsh_targets() {
        let temp_dir =
            std::env::temp_dir().join(format!("pawsh-cwd-resolve-test-{}", std::process::id()));
        std::fs::create_dir_all(&temp_dir).expect("create temp cwd dir");

        let resolved =
            resolve_cli_initial_cwd(Some(&temp_dir)).expect("existing dir should resolve");
        let resolved_str = resolved.to_string_lossy();
        assert!(
            !resolved_str.starts_with(r"\\?\"),
            "resolved CLI CWD must strip Windows verbatim prefix: {resolved_str}"
        );
        assert!(resolved.is_dir());

        // WSL profile defaults to `--cd ~`; applying an explicit CWD must remove `--cd ~` so
        // `wsl.exe` opens in the requested folder instead of `$HOME`.
        let wsl_target = SessionTarget::local(&LocalShellConfig {
            program: Some("wsl.exe".to_string()),
            args: vec![
                "-d".to_string(),
                "Ubuntu".to_string(),
                "--cd".to_string(),
                "~".to_string(),
            ],
            ..LocalShellConfig::default()
        });
        let updated_wsl = apply_cwd_to_local_target(&wsl_target, &temp_dir, true);
        let wsl_cfg = updated_wsl
            .as_local_config()
            .expect("WSL target stays local");
        assert_eq!(wsl_cfg.args, vec!["-d", "Ubuntu"]);
        assert_eq!(wsl_cfg.working_dir.as_deref(), Some(resolved.as_path()));

        // PowerShell `-WorkingDirectory` profile override must also yield to explicit `--cwd`.
        let pwsh_target = SessionTarget::local(&LocalShellConfig {
            program: Some("pwsh.exe".to_string()),
            args: vec![
                "-NoLogo".to_string(),
                "-WorkingDirectory".to_string(),
                "~".to_string(),
            ],
            ..LocalShellConfig::default()
        });
        let updated_pwsh = apply_cwd_to_local_target(&pwsh_target, &temp_dir, true);
        let pwsh_cfg = updated_pwsh
            .as_local_config()
            .expect("PowerShell target stays local");
        assert_eq!(pwsh_cfg.args, vec!["-NoLogo"]);
        assert_eq!(pwsh_cfg.working_dir.as_deref(), Some(resolved.as_path()));

        let _ = std::fs::remove_dir_all(&temp_dir);
    }
}
