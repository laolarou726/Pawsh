//! Live GPUI workbench dispatcher for authenticated local IPC requests (`P2.2`).
//!
//! Executes all 8 `pawsh cli` remote-control commands directly on GPUI's main application loop
//! across every open [`PawshWorkbench`] window with zero plugin compile-time coupling.

use crate::ipc::{
    IpcError, IpcRequest, IpcResponse, IpcResponseData, LaunchConfigListItem, McpServerToolRequest,
    SessionSummary, SplitPaneDirection,
};
use crate::workbench::launch_configs::LaunchConfigInvokeOutcome;
use crate::workbench::sessions::McpApprovalEnqueueRequest;
use crate::workbench::workspace_persistence::{
    apply_cwd_to_local_target, resolve_existing_cwd_dir,
};
use crate::workbench::{
    PawshWorkbench, all_workbench_windows, select_quake_target_window, workbench_from_window,
};
use gpui_kit::{AnyWindowHandle, App, Entity};
use pawsh_core::{
    ConnectionState, LayoutNode, PaneId, PluginId, SessionId, SplitDirection, TabId, ThemePalette,
    WindowId,
};
use pawsh_plugin_api::{HostAction, HostEvent};
use pawsh_term::ExportScope;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone)]
struct LocatedSession {
    window_handle: AnyWindowHandle,
    workbench: Entity<PawshWorkbench>,
    window_id: WindowId,
    tab_id: TabId,
    pane_id: PaneId,
    session_id: SessionId,
    summary: SessionSummary,
}

/// Splits `target_pane` inside `layout` honoring all 4 cardinal directions (`Right`, `Down`,
/// `Left`, `Up`).
///
/// - `Right` / `Down`: places `new_pane` as the second child (`existing | new` or `existing / new`).
/// - `Left` / `Up`: places `new_pane` as the first child (`new | existing` or `new / existing`).
pub fn split_layout_pane_directional(
    layout: &mut LayoutNode,
    target_pane: PaneId,
    direction: SplitPaneDirection,
    new_pane: PaneId,
    new_session: SessionId,
) -> bool {
    let (split_dir, place_before) = match direction {
        SplitPaneDirection::Right => (SplitDirection::Horizontal, false),
        SplitPaneDirection::Down => (SplitDirection::Vertical, false),
        SplitPaneDirection::Left => (SplitDirection::Horizontal, true),
        SplitPaneDirection::Up => (SplitDirection::Vertical, true),
    };
    split_layout_pane_inner(
        layout,
        target_pane,
        split_dir,
        place_before,
        new_pane,
        new_session,
    )
}

fn split_layout_pane_inner(
    node: &mut LayoutNode,
    target_pane: PaneId,
    direction: SplitDirection,
    place_before: bool,
    new_pane: PaneId,
    new_session: SessionId,
) -> bool {
    match node {
        LayoutNode::Leaf {
            pane_id,
            session_id,
        } if *pane_id == target_pane => {
            let existing = LayoutNode::Leaf {
                pane_id: *pane_id,
                session_id: *session_id,
            };
            let added = LayoutNode::Leaf {
                pane_id: new_pane,
                session_id: new_session,
            };
            let (first, second) = if place_before {
                (added, existing)
            } else {
                (existing, added)
            };
            *node = LayoutNode::Split {
                direction,
                ratio: 0.5,
                first: Box::new(first),
                second: Box::new(second),
            };
            true
        }
        LayoutNode::Leaf { .. } => false,
        LayoutNode::Split { first, second, .. } => {
            split_layout_pane_inner(
                first,
                target_pane,
                direction,
                place_before,
                new_pane,
                new_session,
            ) || split_layout_pane_inner(
                second,
                target_pane,
                direction,
                place_before,
                new_pane,
                new_session,
            )
        }
    }
}

/// Encodes text for `pawsh cli send-text`, appending a terminal Enter (`\r`) when
/// `append_newline` is `true` and the text does not already terminate with `\r` or `\n`.
pub fn format_send_text_bytes(text: &str, append_newline: bool) -> Vec<u8> {
    if append_newline && !text.ends_with('\r') && !text.ends_with('\n') {
        let mut out = Vec::with_capacity(text.len() + 1);
        out.extend_from_slice(text.as_bytes());
        out.push(b'\r');
        out
    } else {
        text.as_bytes().to_vec()
    }
}

/// Keeps the last `max_lines` lines of `text` (when `Some`), returning `(sliced_text, line_count)`.
pub fn tail_lines(text: &str, max_lines: Option<usize>) -> (String, usize) {
    if text.is_empty() {
        return (String::new(), 0);
    }
    let all: Vec<&str> = text.lines().collect();
    match max_lines {
        Some(0) => (String::new(), 0),
        Some(limit) if all.len() > limit => {
            let slice = &all[all.len() - limit..];
            (slice.join("\n"), slice.len())
        }
        _ => (all.join("\n"), all.len()),
    }
}

/// Matches a user-supplied session query against candidate [`SessionSummary`] records by exact
/// UUID, compact `u64` hash, or unique case-insensitive UUID prefix.
pub fn resolve_session_index_by_query(
    candidates: &[SessionSummary],
    query: &str,
) -> Result<usize, IpcError> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Err(IpcError::invalid_request("session ID cannot be empty"));
    }

    if let Some(idx) = candidates
        .iter()
        .position(|s| s.session_id.eq_ignore_ascii_case(trimmed))
    {
        return Ok(idx);
    }

    let lower = trimmed.to_ascii_lowercase();
    let prefix_matches: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter_map(|(idx, s)| {
            s.session_id
                .to_ascii_lowercase()
                .starts_with(&lower)
                .then_some(idx)
        })
        .collect();

    match prefix_matches.len() {
        1 => Ok(prefix_matches[0]),
        n if n > 1 => Err(IpcError::invalid_request(format!(
            "ambiguous session ID prefix '{trimmed}' matches {n} sessions"
        ))),
        _ => Err(IpcError::not_found(format!(
            "session '{trimmed}' not found"
        ))),
    }
}

fn slugify_theme_query(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_dash = false;
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Returns `true` if `palette` matches `query` by exact ID, display name, or slugified ID.
pub fn matches_theme_query(palette: &ThemePalette, query: &str) -> bool {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return false;
    }
    if palette.id.eq_ignore_ascii_case(trimmed) || palette.name.eq_ignore_ascii_case(trimmed) {
        return true;
    }
    let slug = slugify_theme_query(trimmed);
    !slug.is_empty()
        && (palette.id.eq_ignore_ascii_case(&slug) || slugify_theme_query(&palette.name) == slug)
}

fn collect_all_sessions(
    windows: &[(AnyWindowHandle, Entity<PawshWorkbench>)],
    active_window: Option<&(AnyWindowHandle, Entity<PawshWorkbench>)>,
    cx: &App,
) -> Vec<LocatedSession> {
    let mut out = Vec::new();
    for (handle, wb_entity) in windows {
        let is_active_window = active_window.is_some_and(|(a, _)| a == handle);
        let wb = wb_entity.read(cx);
        let window_id = wb.state.window_id;
        for tab in &wb.state.tabs {
            let is_active_tab = tab.id == wb.state.active_tab;
            for (pane_id, session_id) in tab.terminal_leaves() {
                let Some(meta) = wb.state.sessions.get(&session_id) else {
                    continue;
                };
                let focused = is_active_window && is_active_tab && pane_id == tab.focused_pane;
                let summary = SessionSummary {
                    session_id: session_id.to_string(),
                    window_id: window_id.to_string(),
                    tab_id: tab.id.to_string(),
                    pane_id: pane_id.to_string(),
                    title: meta.title.clone(),
                    tab_title: tab.title.clone(),
                    transport_id: meta.target.transport_id.clone(),
                    cwd: meta.cwd.clone(),
                    env_tag: meta.target.env_tag.clone(),
                    connected: matches!(meta.connection_state, ConnectionState::Connected),
                    focused,
                    cols: meta.size.cols,
                    rows: meta.size.rows,
                };
                out.push(LocatedSession {
                    window_handle: *handle,
                    workbench: wb_entity.clone(),
                    window_id,
                    tab_id: tab.id,
                    pane_id,
                    session_id,
                    summary,
                });
            }
        }
    }
    out
}

fn resolve_target_session(
    windows: &[(AnyWindowHandle, Entity<PawshWorkbench>)],
    active_window: Option<&(AnyWindowHandle, Entity<PawshWorkbench>)>,
    session_query: Option<&str>,
    cx: &App,
) -> Result<LocatedSession, IpcError> {
    let all = collect_all_sessions(windows, active_window, cx);
    if all.is_empty() {
        return Err(IpcError::not_found("no active terminal sessions"));
    }

    if let Some(query) = session_query {
        let summaries: Vec<SessionSummary> = all.iter().map(|s| s.summary.clone()).collect();
        let idx = resolve_session_index_by_query(&summaries, query)?;
        return Ok(all[idx].clone());
    }

    if let Some(focused) = all.iter().find(|s| s.summary.focused) {
        return Ok(focused.clone());
    }

    if let Some((active_handle, _)) = active_window
        && let Some(in_active) = all.iter().find(|s| s.window_handle == *active_handle)
    {
        return Ok(in_active.clone());
    }

    Ok(all[0].clone())
}

fn validate_optional_cwd(cwd: Option<&str>) -> Result<Option<PathBuf>, IpcError> {
    let Some(raw) = cwd.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let path = PathBuf::from(raw);
    resolve_existing_cwd_dir(&path).map(Some).ok_or_else(|| {
        IpcError::invalid_request(format!("directory does not exist: {}", path.display()))
    })
}

/// Dispatches an authenticated [`IpcRequest`] on GPUI's main application thread against all live
/// [`PawshWorkbench`] windows.
pub fn handle_ipc_request_in_app(request: IpcRequest, cx: &mut App) -> IpcResponse {
    if matches!(request, IpcRequest::Ping) {
        return IpcResponse::ok(IpcResponseData::Pong {
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        });
    }

    let request_kind = match &request {
        IpcRequest::Ping => "ping",
        IpcRequest::ListSessions => "list_sessions",
        IpcRequest::NewWindow { .. } => "new_window",
        IpcRequest::NewTab { .. } => "new_tab",
        IpcRequest::SplitPane { .. } => "split_pane",
        IpcRequest::SendText { .. } => "send_text",
        IpcRequest::GetText { .. } => "get_text",
        IpcRequest::FocusSession { .. } => "focus_session",
        IpcRequest::SetTheme { .. } => "set_theme",
        IpcRequest::ToggleQuake => "toggle_quake",
        IpcRequest::WakeHiddenQuake => "wake_hidden_quake",
        IpcRequest::DispatchCliFlags { .. } => "dispatch_cli_flags",
        IpcRequest::LaunchConfig { .. } => "launch_config",
        IpcRequest::McpToolCall { .. } => "mcp_tool_call",
    };

    let response = handle_ipc_request_inner(request, cx);
    if let IpcResponse::Err { ref error } = response {
        tracing::warn!(request = request_kind, code = ?error.code, error = %error.message, "IPC request failed");
    } else if request_kind != "list_sessions" && request_kind != "get_text" {
        tracing::info!(request = request_kind, "IPC request completed");
    } else {
        tracing::debug!(request = request_kind, "IPC query completed");
    }
    response
}

fn handle_ipc_request_inner(request: IpcRequest, cx: &mut App) -> IpcResponse {
    let windows: Vec<(AnyWindowHandle, Entity<PawshWorkbench>)> = all_workbench_windows(cx);
    let active_window: Option<(AnyWindowHandle, Entity<PawshWorkbench>)> = cx
        .active_window()
        .and_then(|h| workbench_from_window(h, cx).map(|wb| (h, wb)))
        .or_else(|| windows.first().cloned());

    match request {
        IpcRequest::Ping => IpcResponse::ok(IpcResponseData::Pong {
            pid: std::process::id(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        }),
        IpcRequest::ListSessions => {
            let sessions = collect_all_sessions(&windows, active_window.as_ref(), cx)
                .into_iter()
                .map(|s| s.summary)
                .collect();
            IpcResponse::ok(IpcResponseData::Sessions { sessions })
        }
        IpcRequest::NewWindow { cwd } => {
            let validated_cwd = match validate_optional_cwd(cwd.as_deref()) {
                Ok(dir) => dir,
                Err(err) => return IpcResponse::err(err),
            };
            let Some((target_handle, target_wb)) = active_window else {
                return IpcResponse::err(IpcError::unavailable(
                    "no active Pawsh workbench window available",
                ));
            };
            cx.activate(true);
            let res = target_handle.update(cx, |_, window, cx| {
                target_wb.update(cx, |wb, cx| {
                    wb.open_new_workbench_window_with_target(None, validated_cwd, Some(window), cx);
                });
            });
            match res {
                Ok(()) => IpcResponse::ok(IpcResponseData::WindowOpened {
                    window_id: None,
                    message: "opened new Pawsh window".to_string(),
                }),
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to open new Pawsh window: {err}"
                ))),
            }
        }
        IpcRequest::NewTab {
            cwd,
            profile,
            command,
            exec,
            title,
            hold,
        } => {
            let validated_cwd = match validate_optional_cwd(cwd.as_deref()) {
                Ok(dir) => dir,
                Err(err) => return IpcResponse::err(err),
            };
            let Some((target_handle, target_wb)) = active_window else {
                return IpcResponse::err(IpcError::unavailable(
                    "no active Pawsh workbench window available",
                ));
            };
            cx.activate(true);
            let update_res = target_handle.update(cx, |_, window, cx| {
                target_wb.update(cx, |wb, cx| {
                    let exec_target = exec.as_deref().and_then(|argv| {
                        crate::cli::build_exec_session_target(
                            argv,
                            validated_cwd.as_deref(),
                            title.as_deref(),
                        )
                    });
                    let is_exec = exec_target.is_some();
                    let target = if let Some(exec_t) = exec_target {
                        exec_t
                    } else {
                        let mut t = if let Some(ref prof_name) = profile {
                            match wb.resolve_local_profile_target(prof_name) {
                                Some(t) => t,
                                None => {
                                    return Err(IpcError::not_found(format!(
                                        "local terminal profile '{prof_name}' not found"
                                    )));
                                }
                            }
                        } else {
                            wb.state.default_local_target()
                        };
                        if let Some(ref dir) = validated_cwd {
                            t = apply_cwd_to_local_target(&t, dir, true);
                            wb.record_recent_workspace_folder(dir, cx);
                        }
                        t
                    };

                    let (tab_id, pane_id, session_id) =
                        wb.open_new_tab_returning_ids(&target, window, cx);
                    if is_exec && !hold {
                        wb.sessions.auto_close_sessions.insert(session_id);
                    }
                    wb.ensure_quake_visible(window, cx);
                    window.activate_window();

                    if !is_exec
                        && let Some(cmd) =
                            command.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    {
                        let bytes = format_send_text_bytes(cmd, true);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(220))
                                .await;
                            let _ = this.update(cx, |wb, _cx| {
                                wb.sessions.manager.write_bytes(session_id, bytes);
                            });
                        })
                        .detach();
                    }

                    Ok(IpcResponseData::TabOpened {
                        window_id: wb.state.window_id.to_string(),
                        tab_id: tab_id.to_string(),
                        pane_id: pane_id.to_string(),
                        session_id: session_id.to_string(),
                    })
                })
            });

            match update_res {
                Ok(Ok(data)) => IpcResponse::ok(data),
                Ok(Err(err)) => IpcResponse::err(err),
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to open tab in Pawsh window: {err}"
                ))),
            }
        }
        IpcRequest::SplitPane {
            direction,
            cwd,
            session_id,
        } => {
            let validated_cwd = match validate_optional_cwd(cwd.as_deref()) {
                Ok(dir) => dir,
                Err(err) => return IpcResponse::err(err),
            };
            let located = match resolve_target_session(
                &windows,
                active_window.as_ref(),
                session_id.as_deref(),
                cx,
            ) {
                Ok(loc) => loc,
                Err(err) => return IpcResponse::err(err),
            };
            cx.activate(true);
            let wb_entity = located.workbench.clone();
            let update_res = located.window_handle.update(cx, |_, window, cx| {
                wb_entity.update(cx, |wb, cx| {
                    let mut target = wb.state.default_local_target();
                    if let Some(ref dir) = validated_cwd {
                        target = apply_cwd_to_local_target(&target, dir, true);
                        wb.record_recent_workspace_folder(dir, cx);
                    } else if let Some(ref existing_cwd) = located.summary.cwd {
                        let existing_path = Path::new(existing_cwd);
                        if existing_path.is_dir() {
                            target = apply_cwd_to_local_target(&target, existing_path, true);
                        }
                    }
                    let Some((tab_id, new_pane, new_session)) = wb
                        .split_pane_directional_returning_ids(
                            located.pane_id,
                            direction,
                            &target,
                            window,
                            cx,
                        )
                    else {
                        return Err(IpcError::not_found(format!(
                            "pane '{}' could not be split",
                            located.pane_id
                        )));
                    };
                    wb.ensure_quake_visible(window, cx);
                    window.activate_window();
                    Ok(IpcResponseData::PaneSplit {
                        window_id: wb.state.window_id.to_string(),
                        tab_id: tab_id.to_string(),
                        pane_id: new_pane.to_string(),
                        session_id: new_session.to_string(),
                    })
                })
            });
            match update_res {
                Ok(Ok(data)) => IpcResponse::ok(data),
                Ok(Err(err)) => IpcResponse::err(err),
                Err(err) => {
                    IpcResponse::err(IpcError::internal(format!("failed to split pane: {err}")))
                }
            }
        }
        IpcRequest::SendText {
            session_id,
            text,
            append_newline,
        } => {
            let located = match resolve_target_session(
                &windows,
                active_window.as_ref(),
                session_id.as_deref(),
                cx,
            ) {
                Ok(loc) => loc,
                Err(err) => return IpcResponse::err(err),
            };
            let bytes = format_send_text_bytes(&text, append_newline);
            let bytes_written = bytes.len();
            let wb_entity = located.workbench.clone();
            let update_res = located.window_handle.update(cx, |_, window, cx| {
                wb_entity.update(cx, |wb, cx| {
                    wb.dispatch_host_action(
                        HostAction::SendSessionInput {
                            session_id: located.session_id,
                            bytes,
                        },
                        window,
                        cx,
                    );
                });
            });
            match update_res {
                Ok(()) => {
                    tracing::debug!(
                        session_id = %located.session_id,
                        bytes_written,
                        "IPC send-text dispatched"
                    );
                    IpcResponse::ok(IpcResponseData::TextSent {
                        session_id: located.session_id.to_string(),
                        bytes_written,
                    })
                }
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to send text to session: {err}"
                ))),
            }
        }
        IpcRequest::GetText {
            session_id,
            include_scrollback,
            lines,
        } => {
            let located = match resolve_target_session(
                &windows,
                active_window.as_ref(),
                session_id.as_deref(),
                cx,
            ) {
                Ok(loc) => loc,
                Err(err) => return IpcResponse::err(err),
            };
            let worker = located
                .workbench
                .read(cx)
                .sessions
                .manager
                .get(located.session_id)
                .cloned();
            let Some(worker) = worker else {
                return IpcResponse::err(IpcError::not_found(format!(
                    "session '{}' worker is not running",
                    located.session_id
                )));
            };
            let scope = if include_scrollback {
                ExportScope::All
            } else {
                ExportScope::Viewport
            };
            let raw = worker.export_plain_text(scope);
            let (text, line_count) = tail_lines(&raw, lines);
            IpcResponse::ok(IpcResponseData::TextOutput {
                session_id: located.session_id.to_string(),
                text,
                line_count,
            })
        }
        IpcRequest::FocusSession { session_id } => {
            let located = match resolve_target_session(
                &windows,
                active_window.as_ref(),
                Some(&session_id),
                cx,
            ) {
                Ok(loc) => loc,
                Err(err) => return IpcResponse::err(err),
            };
            cx.activate(true);
            let wb_entity = located.workbench.clone();
            let update_res = located.window_handle.update(cx, |_, window, cx| {
                wb_entity.update(cx, |wb, cx| {
                    wb.ensure_quake_visible(window, cx);
                    wb.dispatch_host_action(
                        HostAction::FocusSession {
                            tab_id: located.tab_id,
                            pane_id: located.pane_id,
                        },
                        window,
                        cx,
                    );
                });
                window.activate_window();
            });
            match update_res {
                Ok(()) => IpcResponse::ok(IpcResponseData::SessionFocused {
                    window_id: located.window_id.to_string(),
                    tab_id: located.tab_id.to_string(),
                    pane_id: located.pane_id.to_string(),
                    session_id: located.session_id.to_string(),
                }),
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to focus session: {err}"
                ))),
            }
        }
        IpcRequest::SetTheme { name } => {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return IpcResponse::err(IpcError::invalid_request("theme name cannot be empty"));
            }
            let Some((primary_handle, primary_wb)) = active_window else {
                return IpcResponse::err(IpcError::unavailable(
                    "no active Pawsh workbench window available",
                ));
            };

            let primary_res = primary_handle.update(cx, |_, window, cx| {
                primary_wb.update(cx, |wb, cx| {
                    if !wb
                        .services
                        .plugin_host
                        .is_active(&PluginId::new("pawsh.themes"))
                    {
                        return Err(IpcError::unavailable(
                            "theme plugin 'pawsh.themes' is not active",
                        ));
                    }

                    let ev = HostEvent::CliFlag {
                        flag: "--theme".to_string(),
                        value: Some(trimmed.to_string()),
                    };
                    let mut follow = VecDeque::new();
                    wb.broadcast_host_event(&ev, &mut follow, window, cx);
                    if !follow.is_empty() {
                        wb.dispatch_host_actions(follow.into(), window, cx);
                    }
                    wb.refresh_appearance(window, cx);

                    if !matches_theme_query(&wb.chrome.theme.palette, trimmed) {
                        return Err(IpcError::not_found(format!(
                            "theme '{trimmed}' was not found"
                        )));
                    }

                    let resolved_id = wb.chrome.theme.palette.id.clone();
                    let mut tbl = wb
                        .state
                        .config
                        .plugins
                        .raw_settings("pawsh.themes")
                        .and_then(toml::Value::as_table)
                        .cloned()
                        .unwrap_or_default();
                    tbl.insert(
                        "active_theme".to_string(),
                        toml::Value::String(resolved_id.clone()),
                    );
                    tbl.insert("follow_system".to_string(), toml::Value::Boolean(false));
                    wb.dispatch_host_action(
                        HostAction::SavePluginConfig {
                            plugin_id: PluginId::new("pawsh.themes"),
                            config: toml::Value::Table(tbl),
                        },
                        window,
                        cx,
                    );
                    wb.bump_shared_appearance_revision(cx);
                    Ok(resolved_id)
                })
            });

            match primary_res {
                Ok(Ok(resolved_id)) => {
                    // Propagate theme switch immediately across any other open Pawsh windows.
                    for (win_handle, win_wb) in &windows {
                        if *win_handle == primary_handle {
                            continue;
                        }
                        let theme_arg = resolved_id.clone();
                        let win_wb = win_wb.clone();
                        let _ = win_handle.update(cx, |_, window, cx| {
                            win_wb.update(cx, |wb, cx| {
                                let ev = HostEvent::CliFlag {
                                    flag: "--theme".to_string(),
                                    value: Some(theme_arg),
                                };
                                let mut follow = VecDeque::new();
                                wb.broadcast_host_event(&ev, &mut follow, window, cx);
                                if !follow.is_empty() {
                                    wb.dispatch_host_actions(follow.into(), window, cx);
                                }
                                wb.refresh_appearance(window, cx);
                            });
                        });
                    }
                    IpcResponse::ok(IpcResponseData::ThemeUpdated { theme: resolved_id })
                }
                Ok(Err(err)) => IpcResponse::err(err),
                Err(err) => {
                    IpcResponse::err(IpcError::internal(format!("failed to switch theme: {err}")))
                }
            }
        }
        IpcRequest::ToggleQuake => {
            let Some((target_handle, target_wb)) = select_quake_target_window(cx) else {
                return IpcResponse::err(IpcError::unavailable(
                    "no active Pawsh workbench window available",
                ));
            };
            let update_res = target_handle.update(cx, |_, window, cx| {
                target_wb.update(cx, |wb, cx| {
                    let visible = wb.toggle_quake_window_with_source(true, window, cx);
                    (wb.state.config.window.quake.enabled, visible)
                })
            });
            match update_res {
                Ok((enabled, visible)) => {
                    if visible {
                        cx.activate(true);
                    }
                    IpcResponse::ok(IpcResponseData::QuakeToggled { enabled, visible })
                }
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to toggle Quake visor window: {err}"
                ))),
            }
        }
        IpcRequest::WakeHiddenQuake => {
            let Some((target_handle, target_wb)) = select_quake_target_window(cx) else {
                return IpcResponse::ok(IpcResponseData::QuakeWoken { woken: false });
            };
            let update_res = target_handle.update(cx, |_, window, cx| {
                target_wb.update(cx, |wb, cx| wb.wake_hidden_quake_if_needed(window, cx))
            });
            match update_res {
                Ok(woken) => {
                    if woken {
                        cx.activate(true);
                    }
                    IpcResponse::ok(IpcResponseData::QuakeWoken { woken })
                }
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to wake hidden Quake visor window: {err}"
                ))),
            }
        }
        IpcRequest::DispatchCliFlags { flags } => {
            if flags.is_empty() {
                return IpcResponse::ok(IpcResponseData::CliFlagsDispatched { handled: false });
            }
            let Some((target_handle, target_wb)) = active_window else {
                return IpcResponse::err(IpcError::unavailable(
                    "no active Pawsh workbench window available",
                ));
            };
            cx.activate(true);
            let update_res = target_handle.update(cx, |_, window, cx| {
                target_wb.update(cx, |wb, cx| {
                    if wb.chrome.system_tray.in_tray {
                        wb.chrome.system_tray.restore_from_tray(window);
                    }
                    wb.ensure_quake_visible(window, cx);
                    window.activate_window();
                    let mut follow = VecDeque::new();
                    for (flag, value) in &flags {
                        let ev = HostEvent::CliFlag {
                            flag: flag.clone(),
                            value: value.clone(),
                        };
                        wb.broadcast_host_event(&ev, &mut follow, window, cx);
                    }
                    let handled = !follow.is_empty();
                    if handled {
                        wb.dispatch_host_actions(follow.into(), window, cx);
                    }
                    handled
                })
            });
            match update_res {
                Ok(handled) => IpcResponse::ok(IpcResponseData::CliFlagsDispatched { handled }),
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to dispatch CLI flags to Pawsh window: {err}"
                ))),
            }
        }
        IpcRequest::LaunchConfig { .. } => IpcResponse::err(IpcError::unavailable(
            "Pawsh launch config IPC requests require handle_ipc_request_async_in_app",
        )),
        IpcRequest::McpToolCall { .. } => IpcResponse::err(IpcError::unavailable(
            "Pawsh MCP tool calls require interactive approval via handle_ipc_request_async_in_app",
        )),
    }
}

enum IpcRepoLookup {
    ExplicitRaw(String),
    DiscoveredRoot(PathBuf),
}

/// Asynchronous IPC handler for `pawsh cli launch` (`--list`, user configs, and repo workspaces).
///
/// All filesystem probing and `.pawsh/workspace.toml` reads + SHA-256 verification run off the
/// GPUI UI thread via `cx.background_executor()`, while purely in-memory user configs and
/// `--list` (without `--repo`) reply immediately.
fn handle_ipc_launch_config_async(
    name: Option<&str>,
    repo: Option<&str>,
    list: bool,
    reply_tx: tokio::sync::oneshot::Sender<IpcResponse>,
    cx: &mut App,
) {
    let windows = all_workbench_windows(cx);
    let active_window: Option<(AnyWindowHandle, Entity<PawshWorkbench>)> = cx
        .active_window()
        .and_then(|h| workbench_from_window(h, cx).map(|wb| (h, wb)))
        .or_else(|| windows.first().cloned());

    let Some((target_handle, target_wb)) = active_window else {
        let _ = reply_tx.send(IpcResponse::err(IpcError::unavailable(
            "no active Pawsh workbench window available",
        )));
        return;
    };

    let raw_repo = repo
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    if list {
        let mut items: Vec<LaunchConfigListItem> = target_wb
            .read(cx)
            .launch_config_summaries()
            .into_iter()
            .map(|s| LaunchConfigListItem {
                name: s.name,
                description: s.description,
                source: match s.source {
                    pawsh_plugin_api::LaunchConfigSource::User => "user".to_string(),
                    pawsh_plugin_api::LaunchConfigSource::RepoWorkspace => "workspace".to_string(),
                },
                tab_count: s.tab_count,
                pane_count: s.pane_count,
                repo_root: s.repo_root.map(|p| p.display().to_string()),
                trusted: s.trusted,
                has_startup_commands: s.has_startup_commands,
            })
            .collect();

        let Some(raw) = raw_repo else {
            let _ = reply_tx.send(IpcResponse::ok(IpcResponseData::LaunchConfigs {
                configs: items,
            }));
            return;
        };

        cx.spawn(async move |cx| {
            let loaded: Result<Option<pawsh_config::RepoWorkspaceConfig>, IpcError> = cx
                .background_executor()
                .spawn(async move {
                    let Some(dir) = resolve_existing_cwd_dir(Path::new(&raw)) else {
                        return Err(IpcError::invalid_request(format!(
                            "repository directory does not exist: {raw}"
                        )));
                    };
                    pawsh_config::load_repo_workspace_config(&dir)
                        .map_err(|err| IpcError::invalid_request(err.to_string()))
                })
                .await;

            let resp = match loaded {
                Ok(Some(repo_ws)) => {
                    let trusted = cx.update(|cx| {
                        target_wb
                            .read(cx)
                            .services
                            .launch_configs_state
                            .read()
                            .trust_file
                            .check_trust(&repo_ws.repo_root, &repo_ws.sha256_hex)
                            .is_trusted()
                    });
                    let repo_str = repo_ws.repo_root.display().to_string();
                    for cfg in &repo_ws.configs {
                        if !items.iter().any(|existing| {
                            existing.name.eq_ignore_ascii_case(&cfg.name)
                                && existing.repo_root.as_deref() == Some(repo_str.as_str())
                        }) {
                            items.push(LaunchConfigListItem {
                                name: cfg.name.clone(),
                                description: cfg.description.clone(),
                                source: "workspace".to_string(),
                                tab_count: cfg.tab_count(),
                                pane_count: cfg.pane_count(),
                                repo_root: Some(repo_str.clone()),
                                trusted,
                                has_startup_commands: cfg.has_startup_commands(),
                            });
                        }
                    }
                    IpcResponse::ok(IpcResponseData::LaunchConfigs { configs: items })
                }
                Ok(None) => IpcResponse::ok(IpcResponseData::LaunchConfigs { configs: items }),
                Err(err) => IpcResponse::err(err),
            };
            let _ = reply_tx.send(resp);
        })
        .detach();
        return;
    }

    let Some(cfg_name) = name.map(str::trim).filter(|s| !s.is_empty()) else {
        let _ = reply_tx.send(IpcResponse::err(IpcError::invalid_request(
            "launch config name is required (or pass --list)",
        )));
        return;
    };
    let cfg_name_owned = cfg_name.to_string();

    // Fast in-memory path for user-saved configs when no explicit `--repo` was passed.
    if raw_repo.is_none() && target_wb.read(cx).has_user_launch_config(&cfg_name_owned) {
        cx.activate(true);
        let update_res = target_handle.update(cx, |_, window, cx| {
            target_wb.update(cx, |wb, cx| {
                if wb.chrome.system_tray.in_tray {
                    wb.chrome.system_tray.restore_from_tray(window);
                }
                wb.ensure_quake_visible(window, cx);
                window.activate_window();
                wb.launch_user_config_by_name(&cfg_name_owned, window, cx)
            })
        });
        let resp = match update_res {
            Ok(Some(LaunchConfigInvokeOutcome::Opened {
                name,
                tabs_opened,
                panes_opened,
            })) => IpcResponse::ok(IpcResponseData::LaunchConfigOpened {
                name,
                tabs_opened,
                panes_opened,
                prompting_trust: false,
            }),
            Ok(Some(LaunchConfigInvokeOutcome::PromptingTrust { name, repo_root })) => {
                IpcResponse::err(IpcError::denied(format!(
                    "workspace '{}' requires trust approval for '{name}'",
                    repo_root.display()
                )))
            }
            Ok(None) => IpcResponse::err(IpcError::not_found(format!(
                "launch config '{cfg_name_owned}' not found"
            ))),
            Err(err) => IpcResponse::err(IpcError::internal(format!(
                "failed to launch config: {err}"
            ))),
        };
        let _ = reply_tx.send(resp);
        return;
    }

    // Repository workspace lookup: offload filesystem canonicalization, read, and SHA-256 to
    // `background_executor()` so the GPUI UI thread never performs blocking disk I/O.
    let lookup = if let Some(raw) = raw_repo {
        IpcRepoLookup::ExplicitRaw(raw)
    } else if let Some(root) = target_wb
        .read(cx)
        .find_active_repo_root_for_config(&cfg_name_owned)
    {
        IpcRepoLookup::DiscoveredRoot(root)
    } else {
        let _ = reply_tx.send(IpcResponse::err(IpcError::not_found(format!(
            "launch config '{cfg_name_owned}' not found"
        ))));
        return;
    };

    cx.spawn(async move |cx| {
        let loaded: Result<pawsh_config::RepoWorkspaceConfig, IpcError> = cx
            .background_executor()
            .spawn(async move {
                let (repo_dir, missing_msg) = match lookup {
                    IpcRepoLookup::ExplicitRaw(raw) => {
                        let Some(dir) = resolve_existing_cwd_dir(Path::new(&raw)) else {
                            return Err(IpcError::invalid_request(format!(
                                "repository directory does not exist: {raw}"
                            )));
                        };
                        let msg =
                            format!("no `.pawsh/workspace.toml` found in '{}'", dir.display());
                        (dir, msg)
                    }
                    IpcRepoLookup::DiscoveredRoot(root) => {
                        let msg = format!(
                            "`.pawsh/workspace.toml` was removed from '{}'",
                            root.display()
                        );
                        (root, msg)
                    }
                };
                match pawsh_config::load_repo_workspace_config(&repo_dir) {
                    Ok(Some(ws)) => Ok(ws),
                    Ok(None) => Err(IpcError::not_found(missing_msg)),
                    Err(err) => Err(IpcError::invalid_request(err.to_string())),
                }
            })
            .await;

        let resp = match loaded {
            Ok(repo_ws) => cx.update(|cx| {
                cx.activate(true);
                let update_res = target_handle.update(cx, |_, window, cx| {
                    target_wb.update(cx, |wb, cx| {
                        if wb.chrome.system_tray.in_tray {
                            wb.chrome.system_tray.restore_from_tray(window);
                        }
                        wb.ensure_quake_visible(window, cx);
                        window.activate_window();
                        wb.invoke_repo_workspace_config(repo_ws, &cfg_name_owned, window, cx)
                    })
                });
                match update_res {
                    Ok(Ok(LaunchConfigInvokeOutcome::Opened {
                        name,
                        tabs_opened,
                        panes_opened,
                    })) => IpcResponse::ok(IpcResponseData::LaunchConfigOpened {
                        name,
                        tabs_opened,
                        panes_opened,
                        prompting_trust: false,
                    }),
                    Ok(Ok(LaunchConfigInvokeOutcome::PromptingTrust { name, repo_root })) => {
                        IpcResponse::err(IpcError::denied(format!(
                            "workspace '{}' is untrusted or its `.pawsh/workspace.toml` changed; review and approve '{name}' in the Pawsh Workspace Trust prompt",
                            repo_root.display()
                        )))
                    }
                    Ok(Err(msg)) => {
                        if msg.contains("not found") {
                            IpcResponse::err(IpcError::not_found(msg))
                        } else {
                            IpcResponse::err(IpcError::invalid_request(msg))
                        }
                    }
                    Err(err) => IpcResponse::err(IpcError::internal(format!(
                        "failed to launch config: {err}"
                    ))),
                }
            }),
            Err(err) => IpcResponse::err(err),
        };
        let _ = reply_tx.send(resp);
    })
    .detach();
}

/// Dispatches an authenticated [`IpcRequest`] on GPUI's main thread, supporting asynchronous
/// user-approval modals for opt-in `pawsh mcp` tool calls (`IpcRequest::McpToolCall`) and
/// non-blocking off-UI-thread project workspace resolution for `pawsh cli launch`.
pub fn handle_ipc_request_async_in_app(
    request: IpcRequest,
    reply_tx: tokio::sync::oneshot::Sender<IpcResponse>,
    cx: &mut App,
) {
    let tool = match request {
        IpcRequest::McpToolCall { tool } => tool,
        IpcRequest::LaunchConfig { name, repo, list } => {
            handle_ipc_launch_config_async(name.as_deref(), repo.as_deref(), list, reply_tx, cx);
            return;
        }
        other => {
            let resp = handle_ipc_request_in_app(other, cx);
            let _ = reply_tx.send(resp);
            return;
        }
    };

    let windows = all_workbench_windows(cx);
    let active_window: Option<(AnyWindowHandle, Entity<PawshWorkbench>)> = cx
        .active_window()
        .and_then(|h| workbench_from_window(h, cx).map(|wb| (h, wb)))
        .or_else(|| windows.first().cloned());

    let Some((primary_handle, primary_wb)) = active_window.clone() else {
        let _ = reply_tx.send(IpcResponse::err(IpcError::unavailable(
            "no active Pawsh workbench window available for MCP approval",
        )));
        return;
    };

    let mcp_cfg = crate::mcp_server::read_mcp_server_config(&primary_wb.read(cx).state.config);
    if !mcp_cfg.enabled {
        let _ = reply_tx.send(IpcResponse::err(IpcError::disabled(
            "Pawsh MCP Server is disabled by default. Enable it in Preferences -> AI & Agents (AI Assistant -> Agent Mode & MCP, or AI & MCP).",
        )));
        return;
    }

    // Validate tool bounds and pin exact target session metadata before showing approval modal
    // so focus changes before clicking Approve can never redirect execution to another session.
    let (
        pinned_session_id,
        target_session_label,
        target_cwd,
        target_env_tag,
        modal_handle,
        modal_wb,
    ) = match &tool {
        McpServerToolRequest::ListSessions => (
            None,
            "All open sessions".to_string(),
            None,
            None,
            primary_handle,
            primary_wb,
        ),
        McpServerToolRequest::ReadScrollback { session_id, .. } => {
            match resolve_target_session(
                &windows,
                active_window.as_ref(),
                session_id.as_deref(),
                cx,
            ) {
                Ok(loc) => (
                    Some(loc.session_id),
                    format!("{} ({})", loc.summary.title, loc.summary.session_id),
                    loc.summary.cwd,
                    loc.summary.env_tag,
                    loc.window_handle,
                    loc.workbench,
                ),
                Err(err) => {
                    let _ = reply_tx.send(IpcResponse::err(err));
                    return;
                }
            }
        }
        McpServerToolRequest::SendText {
            session_id, text, ..
        } => {
            if text.is_empty() {
                let _ = reply_tx.send(IpcResponse::err(IpcError::invalid_request(
                    "send_text text must not be empty",
                )));
                return;
            }
            if text.len() > crate::mcp_server::MAX_MCP_SEND_TEXT_BYTES {
                let _ = reply_tx.send(IpcResponse::err(IpcError::invalid_request(format!(
                    "send_text text exceeds maximum {} bytes",
                    crate::mcp_server::MAX_MCP_SEND_TEXT_BYTES
                ))));
                return;
            }
            match resolve_target_session(
                &windows,
                active_window.as_ref(),
                session_id.as_deref(),
                cx,
            ) {
                Ok(loc) => (
                    Some(loc.session_id),
                    format!("{} ({})", loc.summary.title, loc.summary.session_id),
                    loc.summary.cwd,
                    loc.summary.env_tag,
                    loc.window_handle,
                    loc.workbench,
                ),
                Err(err) => {
                    let _ = reply_tx.send(IpcResponse::err(err));
                    return;
                }
            }
        }
    };

    cx.activate(true);
    let enqueue_req = McpApprovalEnqueueRequest {
        tool,
        pinned_session_id,
        target_session_label,
        target_cwd,
        target_env_tag,
        timeout_secs: mcp_cfg.approval_timeout_secs,
        reply_tx,
    };
    let mut enqueue_slot = Some(enqueue_req);
    let update_res = modal_handle.update(cx, |_, window, cx| {
        modal_wb.update(cx, |wb, cx| {
            if wb.chrome.system_tray.in_tray {
                wb.chrome.system_tray.restore_from_tray(window);
            }
            wb.ensure_quake_visible(window, cx);
            if let Some(req) = enqueue_slot.take() {
                wb.enqueue_mcp_approval_request(req, window, cx);
            }
        });
        window.activate_window();
    });
    if let Err(err) = update_res
        && let Some(req) = enqueue_slot.take()
    {
        let _ = req
            .reply_tx
            .send(IpcResponse::err(IpcError::internal(format!(
                "failed to open Pawsh MCP approval modal: {err}"
            ))));
    }
}

/// Scrubs the full scrollback buffer through P1.5 [`pawsh_core::SecretRedactor`] BEFORE slicing
/// to `max_lines` so multi-line secrets (such as PEM private key blocks) straddling the line
/// boundary cannot lose their opening marker and leak unredacted key material.
pub(crate) fn redact_and_tail_scrollback(
    raw: String,
    max_lines: usize,
    redactor: &pawsh_core::SecretRedactor,
) -> (String, usize, usize) {
    let raw = zeroize::Zeroizing::new(raw);
    let outcome = redactor.redact_detailed(&raw);
    let (tailed, line_count) = tail_lines(&outcome.text, Some(max_lines));
    (tailed, line_count, outcome.redacted_count)
}

fn resolve_pinned_session(
    windows: &[(AnyWindowHandle, Entity<PawshWorkbench>)],
    active_window: Option<&(AnyWindowHandle, Entity<PawshWorkbench>)>,
    pinned_session_id: Option<SessionId>,
    cx: &App,
) -> Result<LocatedSession, IpcError> {
    let Some(expected_id) = pinned_session_id else {
        return Err(IpcError::invalid_request(
            "approved MCP request missing pinned target session",
        ));
    };
    collect_all_sessions(windows, active_window, cx)
        .into_iter()
        .find(|s| s.session_id == expected_id)
        .ok_or_else(|| {
            IpcError::not_found(format!(
                "approved target session '{expected_id}' is no longer open"
            ))
        })
}

/// Executes an explicitly user-approved Pawsh MCP tool request on GPUI's main loop.
///
/// Re-verifies opt-in config state, executes strictly against `pinned_session_id` (preventing
/// focus-switch TOCTOU), and enforces full-buffer P1.5 [`pawsh_core::SecretRedactor`] scrubbing
/// on `read_scrollback` output BEFORE truncating to `max_lines`.
pub fn execute_approved_mcp_tool_in_app(
    tool: &McpServerToolRequest,
    pinned_session_id: Option<SessionId>,
    cx: &mut App,
) -> IpcResponse {
    let windows = all_workbench_windows(cx);
    let active_window: Option<(AnyWindowHandle, Entity<PawshWorkbench>)> = cx
        .active_window()
        .and_then(|h| workbench_from_window(h, cx).map(|wb| (h, wb)))
        .or_else(|| windows.first().cloned());

    let Some((_, primary_wb)) = active_window.as_ref() else {
        return IpcResponse::err(IpcError::unavailable(
            "no active Pawsh workbench window available",
        ));
    };
    if !crate::mcp_server::read_mcp_server_config(&primary_wb.read(cx).state.config).enabled {
        return IpcResponse::err(IpcError::disabled(
            "Pawsh MCP Server was disabled before approval completed",
        ));
    }

    match tool {
        McpServerToolRequest::ListSessions => {
            let sessions: Vec<serde_json::Value> =
                collect_all_sessions(&windows, active_window.as_ref(), cx)
                    .into_iter()
                    .map(|s| {
                        serde_json::json!({
                            "session_id": s.summary.session_id,
                            "title": s.summary.title,
                            "tab_title": s.summary.tab_title,
                            "cwd": s.summary.cwd,
                            "env_tag": s.summary.env_tag,
                            "transport_id": s.summary.transport_id,
                            "connected": s.summary.connected,
                            "focused": s.summary.focused,
                            "cols": s.summary.cols,
                            "rows": s.summary.rows,
                        })
                    })
                    .collect();
            IpcResponse::ok(IpcResponseData::McpToolResult {
                payload: serde_json::json!({
                    "count": sessions.len(),
                    "sessions": sessions,
                }),
                redacted_count: 0,
            })
        }
        McpServerToolRequest::ReadScrollback { lines, .. } => {
            let located = match resolve_pinned_session(
                &windows,
                active_window.as_ref(),
                pinned_session_id,
                cx,
            ) {
                Ok(loc) => loc,
                Err(err) => return IpcResponse::err(err),
            };
            let (worker, redactor) = {
                let wb = located.workbench.read(cx);
                (
                    wb.sessions.manager.get(located.session_id).cloned(),
                    crate::mcp_server::build_pawsh_mcp_redactor(&wb.state.config),
                )
            };
            let Some(worker) = worker else {
                return IpcResponse::err(IpcError::not_found(format!(
                    "session '{}' worker is not running",
                    located.session_id
                )));
            };
            let max_lines = lines
                .unwrap_or(crate::mcp_server::DEFAULT_MCP_SCROLLBACK_LINES)
                .clamp(1, crate::mcp_server::MAX_MCP_SCROLLBACK_LINES);
            let raw = worker.export_plain_text(ExportScope::All);
            let (text, line_count, redacted_count) =
                redact_and_tail_scrollback(raw, max_lines, &redactor);
            IpcResponse::ok(IpcResponseData::McpToolResult {
                payload: serde_json::json!({
                    "session_id": located.session_id.to_string(),
                    "title": located.summary.title,
                    "env_tag": located.summary.env_tag,
                    "line_count": line_count,
                    "text": text,
                }),
                redacted_count,
            })
        }
        McpServerToolRequest::SendText {
            text,
            append_newline,
            ..
        } => {
            if text.is_empty() || text.len() > crate::mcp_server::MAX_MCP_SEND_TEXT_BYTES {
                return IpcResponse::err(IpcError::invalid_request(
                    "send_text text is empty or exceeds maximum allowed size",
                ));
            }
            let located = match resolve_pinned_session(
                &windows,
                active_window.as_ref(),
                pinned_session_id,
                cx,
            ) {
                Ok(loc) => loc,
                Err(err) => return IpcResponse::err(err),
            };
            let bytes = format_send_text_bytes(text, *append_newline);
            let bytes_written = bytes.len();
            let wb_entity = located.workbench.clone();
            let update_res = located.window_handle.update(cx, |_, window, cx| {
                wb_entity.update(cx, |wb, cx| {
                    wb.dispatch_host_action(
                        HostAction::SendSessionInput {
                            session_id: located.session_id,
                            bytes,
                        },
                        window,
                        cx,
                    );
                });
            });
            match update_res {
                Ok(()) => IpcResponse::ok(IpcResponseData::McpToolResult {
                    payload: serde_json::json!({
                        "session_id": located.session_id.to_string(),
                        "title": located.summary.title,
                        "bytes_written": bytes_written,
                        "append_newline": *append_newline,
                    }),
                    redacted_count: 0,
                }),
                Err(err) => IpcResponse::err(IpcError::internal(format!(
                    "failed to send text to session: {err}"
                ))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::IpcErrorCode;

    #[test]
    fn split_layout_pane_directional_handles_all_four_directions() {
        let p1 = PaneId::new();
        let s1 = SessionId::new();
        let p2 = PaneId::new();
        let s2 = SessionId::new();

        // Right -> Horizontal, new pane is second
        let mut layout_r = LayoutNode::leaf(p1, s1);
        assert!(split_layout_pane_directional(
            &mut layout_r,
            p1,
            SplitPaneDirection::Right,
            p2,
            s2
        ));
        assert_eq!(layout_r.pane_ids(), vec![p1, p2]);
        assert!(matches!(
            layout_r,
            LayoutNode::Split {
                direction: SplitDirection::Horizontal,
                ..
            }
        ));

        // Left -> Horizontal, new pane is FIRST
        let mut layout_l = LayoutNode::leaf(p1, s1);
        assert!(split_layout_pane_directional(
            &mut layout_l,
            p1,
            SplitPaneDirection::Left,
            p2,
            s2
        ));
        assert_eq!(layout_l.pane_ids(), vec![p2, p1]);
        assert!(matches!(
            layout_l,
            LayoutNode::Split {
                direction: SplitDirection::Horizontal,
                ..
            }
        ));

        // Down -> Vertical, new pane is second
        let mut layout_d = LayoutNode::leaf(p1, s1);
        assert!(split_layout_pane_directional(
            &mut layout_d,
            p1,
            SplitPaneDirection::Down,
            p2,
            s2
        ));
        assert_eq!(layout_d.pane_ids(), vec![p1, p2]);
        assert!(matches!(
            layout_d,
            LayoutNode::Split {
                direction: SplitDirection::Vertical,
                ..
            }
        ));

        // Up -> Vertical, new pane is FIRST
        let mut layout_u = LayoutNode::leaf(p1, s1);
        assert!(split_layout_pane_directional(
            &mut layout_u,
            p1,
            SplitPaneDirection::Up,
            p2,
            s2
        ));
        assert_eq!(layout_u.pane_ids(), vec![p2, p1]);
        assert!(matches!(
            layout_u,
            LayoutNode::Split {
                direction: SplitDirection::Vertical,
                ..
            }
        ));
    }

    #[test]
    fn tail_lines_and_send_text_encoding_behave_accurately() {
        assert_eq!(tail_lines("", Some(5)), (String::new(), 0));
        assert_eq!(tail_lines("a\nb\nc\nd\n", Some(2)), ("c\nd".to_string(), 2));
        assert_eq!(tail_lines("a\nb\nc", None), ("a\nb\nc".to_string(), 3));
        assert_eq!(tail_lines("a\nb", Some(0)), (String::new(), 0));

        assert_eq!(format_send_text_bytes("echo hi", true), b"echo hi\r");
        assert_eq!(format_send_text_bytes("echo hi", false), b"echo hi");
        assert_eq!(format_send_text_bytes("echo hi\r", true), b"echo hi\r");
    }

    #[test]
    fn resolve_session_index_supports_exact_unique_prefix_and_rejects_ambiguous() {
        let make = |id: &str| SessionSummary {
            session_id: id.to_string(),
            window_id: "w1".to_string(),
            tab_id: "t1".to_string(),
            pane_id: "p1".to_string(),
            title: "sh".to_string(),
            tab_title: "sh".to_string(),
            transport_id: "local".to_string(),
            cwd: None,
            env_tag: None,
            connected: true,
            focused: false,
            cols: 80,
            rows: 24,
        };
        let list = vec![
            make("aa111111-0000-4000-8000-000000000001"),
            make("aa222222-0000-4000-8000-000000000002"),
            make("bb333333-0000-4000-8000-000000000003"),
        ];

        assert_eq!(
            resolve_session_index_by_query(&list, "bb333333-0000-4000-8000-000000000003"),
            Ok(2)
        );
        assert_eq!(resolve_session_index_by_query(&list, "aa22"), Ok(1));
        assert_eq!(resolve_session_index_by_query(&list, "BB33"), Ok(2));

        let amb = resolve_session_index_by_query(&list, "aa").unwrap_err();
        assert_eq!(amb.code, IpcErrorCode::InvalidRequest);

        let missing = resolve_session_index_by_query(&list, "cc99").unwrap_err();
        assert_eq!(missing.code, IpcErrorCode::NotFound);
    }

    #[test]
    fn matches_theme_query_handles_id_name_and_slug() {
        let mut p = ThemePalette::core_default();
        p.id = "tokyo-night".to_string();
        p.name = "Tokyo Night".to_string();

        assert!(matches_theme_query(&p, "tokyo-night"));
        assert!(matches_theme_query(&p, "Tokyo Night"));
        assert!(matches_theme_query(&p, "tokyo night"));
        assert!(matches_theme_query(&p, "TOKYO_NIGHT"));
        assert!(!matches_theme_query(&p, "dracula"));
    }
}
