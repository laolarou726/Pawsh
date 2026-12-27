//! Linux Freedesktop XDG `.desktop` quicklist backend (`~/.local/share/applications/pawsh.desktop`).
//!
//! Updates `[Desktop Entry]` `Actions=...` and managed `[Desktop Action quick-launch-...]` sections
//! atomically so GNOME Dash, KDE Plasma Task Manager, Cinnamon, XFCE, and Plank display Pawsh's
//! pinned and recent sessions on icon right-click, while preserving any user-customized keys or
//! non-managed actions verbatim.
//!
//! All escaping, rendering, stripping, and file-sync helpers are compiled on every platform for full
//! unit-test coverage.

use crate::platform::OsMenuSyncRequest;
use crate::state::{compute_entry_id, sanitize_launch_config_cli_name, sanitize_single_line};
use pawsh_core::LOCAL_TRANSPORT_ID;
use std::path::Path;

/// Prefix identifying desktop action IDs and sections managed by `pawsh.quick_launch`.
pub const MANAGED_ACTION_PREFIX: &str = "quick-launch-";

/// Prefix identifying managed desktop action sections for named launch configs.
pub const MANAGED_LAUNCH_CONFIG_ACTION_PREFIX: &str = "quick-launch-cfg-";

/// Managed quick-task action ID for opening a new Pawsh window.
pub const MANAGED_NEW_WINDOW_ACTION: &str = "quick-launch-new-window";

/// Managed quick-task action ID for opening a new local terminal tab.
pub const MANAGED_NEW_TAB_ACTION: &str = "quick-launch-new-tab";

/// Escapes a single command-line argument according to the Freedesktop Desktop Entry Spec
/// (`Exec` key quoting rules + `%` -> `%%` field code escaping).
#[must_use]
pub fn escape_desktop_exec_arg(arg: &str) -> String {
    let needs_quotes = arg.is_empty()
        || arg.chars().any(|ch| {
            matches!(
                ch,
                ' ' | '\t'
                    | '\n'
                    | '\r'
                    | '"'
                    | '\''
                    | '\\'
                    | '>'
                    | '<'
                    | '~'
                    | '|'
                    | '&'
                    | ';'
                    | '$'
                    | '*'
                    | '?'
                    | '#'
                    | '('
                    | ')'
                    | '`'
            )
        });

    let mut out = String::with_capacity(arg.len() + 4);
    if needs_quotes {
        out.push('"');
    }
    for ch in arg.chars() {
        match ch {
            '%' => out.push_str("%%"),
            '"' | '`' | '$' | '\\' if needs_quotes => {
                out.push('\\');
                out.push(ch);
            }
            '\r' | '\n' => {}
            other => out.push(other),
        }
    }
    if needs_quotes {
        out.push('"');
    }
    out
}

/// Sanitizes a `.desktop` key value (`Name=`, `Comment=`, etc.) into a single line without control
/// characters.
#[must_use]
pub fn sanitize_desktop_value(raw: &str) -> String {
    sanitize_single_line(raw)
}

/// Default Freedesktop `.desktop` template used when neither a user override nor a system-installed
/// `pawsh.desktop` exists yet.
#[must_use]
pub fn default_desktop_entry_template(exe_path: &str) -> String {
    let escaped_exe = escape_desktop_exec_arg(exe_path);
    format!(
        "[Desktop Entry]\n\
         Version=1.0\n\
         Type=Application\n\
         Name=Pawsh\n\
         GenericName=Terminal Emulator & SSH Client\n\
         Comment=GPU-accelerated terminal emulator and pure-Rust SSH client\n\
         Exec={escaped_exe}\n\
         Icon=pawsh\n\
         Terminal=false\n\
         Categories=System;TerminalEmulator;Utility;Development;\n\
         Keywords=shell;prompt;command;commandline;cmd;ssh;terminal;\n\
         StartupNotify=true\n\
         StartupWMClass=pawsh\n\
         X-TerminalArgExec=-e\n\
         X-TerminalArgTitle=-T\n\
         X-TerminalArgDir=--working-directory=\n\
         X-TerminalArgHold=--hold\n"
    )
}

#[derive(Clone, Debug)]
struct DesktopSection {
    header: Option<String>,
    lines: Vec<String>,
}

fn parse_desktop_sections(content: &str) -> Vec<DesktopSection> {
    let mut sections: Vec<DesktopSection> = Vec::new();
    let mut current = DesktopSection {
        header: None,
        lines: Vec::new(),
    };

    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            if current.header.is_some() || !current.lines.is_empty() {
                sections.push(current);
            }
            current = DesktopSection {
                header: Some(trimmed.to_string()),
                lines: Vec::new(),
            };
        } else {
            current.lines.push(line.to_string());
        }
    }
    if current.header.is_some() || !current.lines.is_empty() {
        sections.push(current);
    }
    sections
}

fn is_managed_action_header(header: &str) -> bool {
    let prefix = format!("[Desktop Action {MANAGED_ACTION_PREFIX}");
    header.starts_with(&prefix) && header.ends_with(']')
}

fn parse_actions_value(raw: &str) -> Vec<String> {
    raw.split(';')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(ToString::to_string)
        .collect()
}

fn serialize_sections(sections: &[DesktopSection]) -> String {
    let mut out = String::new();
    for (idx, sec) in sections.iter().enumerate() {
        let mut trimmed_lines = sec.lines.clone();
        while trimmed_lines.last().is_some_and(|l| l.trim().is_empty()) {
            trimmed_lines.pop();
        }
        if sec.header.is_none() && trimmed_lines.is_empty() {
            continue;
        }
        if idx > 0 && !out.is_empty() {
            out.push('\n');
        }
        if let Some(ref header) = sec.header {
            out.push_str(header);
            out.push('\n');
        }
        for line in &trimmed_lines {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// Renders an updated `.desktop` file incorporating `req`'s quick-launch entries and optional quick
/// tasks while preserving all user-defined keys and non-managed actions.
#[must_use]
pub fn render_desktop_entry_with_quick_launch(
    base_content: Option<&str>,
    exe_path: &str,
    req: &OsMenuSyncRequest,
) -> String {
    let seed = base_content.filter(|s| !s.trim().is_empty()).map_or_else(
        || default_desktop_entry_template(exe_path),
        ToString::to_string,
    );

    if !req.enabled {
        return strip_quick_launch_actions(&seed);
    }

    let mut sections = parse_desktop_sections(&seed);
    sections.retain(|sec| {
        sec.header
            .as_deref()
            .is_none_or(|hdr| !is_managed_action_header(hdr))
    });

    if !sections
        .iter()
        .any(|s| s.header.as_deref() == Some("[Desktop Entry]"))
    {
        sections = parse_desktop_sections(&default_desktop_entry_template(exe_path));
    }

    let escaped_exe = escape_desktop_exec_arg(exe_path);
    let home_dir = req.home_dir.as_deref();

    // Collect preserved non-managed action IDs from `[Desktop Entry]` so we avoid duplicating a
    // pre-existing `new-window` action shipped by the package `.desktop` file.
    let mut preserved_actions: Vec<String> = Vec::new();
    if let Some(entry_sec) = sections
        .iter()
        .find(|s| s.header.as_deref() == Some("[Desktop Entry]"))
    {
        for line in &entry_sec.lines {
            if let Some(rest) = line.strip_prefix("Actions=") {
                for id in parse_actions_value(rest) {
                    if !id.starts_with(MANAGED_ACTION_PREFIX)
                        && !preserved_actions.iter().any(|a| a == &id)
                    {
                        preserved_actions.push(id);
                    }
                }
            }
        }
    }

    let mut managed_action_ids: Vec<String> = Vec::new();
    let mut managed_sections: Vec<DesktopSection> = Vec::new();

    for cfg in &req.launch_configs {
        let Some(clean_name) = sanitize_launch_config_cli_name(&cfg.name) else {
            continue;
        };
        let (action_key, exec) = if let Some(ref root) = cfg.repo_root {
            let raw_root = root.to_string_lossy();
            if raw_root.trim().is_empty() || raw_root.chars().any(char::is_control) {
                continue;
            }
            let escaped_repo = escape_desktop_exec_arg(&raw_root);
            let escaped_name = escape_desktop_exec_arg(&clean_name);
            (
                format!("repo:{raw_root}:{clean_name}"),
                format!("{escaped_exe} cli launch --repo {escaped_repo} -- {escaped_name}"),
            )
        } else {
            let escaped_name = escape_desktop_exec_arg(&clean_name);
            (
                format!("user:{clean_name}"),
                format!("{escaped_exe} cli launch -- {escaped_name}"),
            )
        };
        let action_id = format!(
            "{MANAGED_LAUNCH_CONFIG_ACTION_PREFIX}{}",
            compute_entry_id(&action_key)
        );
        if managed_action_ids
            .iter()
            .any(|existing| existing == &action_id)
        {
            continue;
        }
        let label = sanitize_desktop_value(&format!(
            "{}: {}",
            req.labels.category_launch_configs,
            cfg.os_menu_label()
        ));
        managed_action_ids.push(action_id.clone());
        managed_sections.push(DesktopSection {
            header: Some(format!("[Desktop Action {action_id}]")),
            lines: vec![
                format!("Name={label}"),
                format!("Exec={exec}"),
                "Icon=pawsh".to_string(),
            ],
        });
    }

    for entry in &req.entries {
        let action_id = format!("{MANAGED_ACTION_PREFIX}{}", entry.id);
        let raw_label = if entry.pinned {
            format!("★ {}", entry.os_flat_menu_label(home_dir))
        } else {
            entry.os_flat_menu_label(home_dir)
        };
        let label = sanitize_desktop_value(&raw_label);
        let icon = if entry.transport_id == LOCAL_TRANSPORT_ID && entry.local_dir_path().is_some() {
            "folder"
        } else {
            "pawsh"
        };
        let exec = format!("{escaped_exe} --reuse-instance --open-history {}", entry.id);

        managed_action_ids.push(action_id.clone());
        managed_sections.push(DesktopSection {
            header: Some(format!("[Desktop Action {action_id}]")),
            lines: vec![
                format!("Name={label}"),
                format!("Exec={exec}"),
                format!("Icon={icon}"),
            ],
        });
    }

    if req.show_quick_tasks {
        let has_existing_new_window = preserved_actions
            .iter()
            .any(|id| id.eq_ignore_ascii_case("new-window"));
        if !has_existing_new_window {
            managed_action_ids.push(MANAGED_NEW_WINDOW_ACTION.to_string());
            managed_sections.push(DesktopSection {
                header: Some(format!("[Desktop Action {MANAGED_NEW_WINDOW_ACTION}]")),
                lines: vec![
                    format!(
                        "Name={}",
                        sanitize_desktop_value(&req.labels.task_new_window)
                    ),
                    format!("Exec={escaped_exe} --new-instance"),
                    "Icon=pawsh".to_string(),
                ],
            });
        }

        managed_action_ids.push(MANAGED_NEW_TAB_ACTION.to_string());
        managed_sections.push(DesktopSection {
            header: Some(format!("[Desktop Action {MANAGED_NEW_TAB_ACTION}]")),
            lines: vec![
                format!("Name={}", sanitize_desktop_value(&req.labels.task_new_tab)),
                format!("Exec={escaped_exe} --reuse-instance"),
                "Icon=pawsh".to_string(),
            ],
        });
    }

    let mut combined_actions =
        Vec::with_capacity(managed_action_ids.len() + preserved_actions.len());
    combined_actions.extend(managed_action_ids);
    combined_actions.extend(preserved_actions);

    let actions_line = if combined_actions.is_empty() {
        None
    } else {
        Some(format!("Actions={};", combined_actions.join(";")))
    };

    if let Some(entry_sec) = sections
        .iter_mut()
        .find(|s| s.header.as_deref() == Some("[Desktop Entry]"))
    {
        while entry_sec.lines.last().is_some_and(|l| l.trim().is_empty()) {
            entry_sec.lines.pop();
        }
        let mut replaced_actions = false;
        entry_sec.lines.retain_mut(|line| {
            if line.starts_with("Actions=") {
                if let Some(ref next) = actions_line {
                    if replaced_actions {
                        false
                    } else {
                        line.clone_from(next);
                        replaced_actions = true;
                        true
                    }
                } else {
                    false
                }
            } else {
                true
            }
        });
        if !replaced_actions && let Some(next) = actions_line {
            entry_sec.lines.push(next);
        }
    }

    sections.extend(managed_sections);
    serialize_sections(&sections)
}

/// Removes all `quick-launch-*` entries from `Actions=` and drops every managed
/// `[Desktop Action quick-launch-...]` section while leaving all other keys/actions intact.
#[must_use]
pub fn strip_quick_launch_actions(content: &str) -> String {
    let mut sections = parse_desktop_sections(content);
    sections.retain(|sec| {
        sec.header
            .as_deref()
            .is_none_or(|hdr| !is_managed_action_header(hdr))
    });

    if let Some(entry_sec) = sections
        .iter_mut()
        .find(|s| s.header.as_deref() == Some("[Desktop Entry]"))
    {
        entry_sec.lines.retain_mut(|line| {
            if let Some(rest) = line.strip_prefix("Actions=") {
                let kept: Vec<String> = parse_actions_value(rest)
                    .into_iter()
                    .filter(|id| !id.starts_with(MANAGED_ACTION_PREFIX))
                    .collect();
                if kept.is_empty() {
                    false
                } else {
                    *line = format!("Actions={};", kept.join(";"));
                    true
                }
            } else {
                true
            }
        });
    }

    serialize_sections(&sections)
}

/// Synchronizes a specific `.desktop` file path atomically using optional system fallback sources.
pub fn sync_desktop_file_at(
    target_path: &Path,
    fallback_sources: &[&Path],
    exe_path: &str,
    req: &OsMenuSyncRequest,
) -> std::io::Result<()> {
    let base_content = if target_path.is_file() {
        std::fs::read_to_string(target_path).ok()
    } else {
        fallback_sources
            .iter()
            .find_map(|src| std::fs::read_to_string(src).ok())
    };
    let rendered = render_desktop_entry_with_quick_launch(base_content.as_deref(), exe_path, req);
    if base_content.as_deref() == Some(rendered.as_str()) && target_path.is_file() {
        return Ok(());
    }
    pawsh_core::fs::atomic_write(target_path, rendered.as_bytes())
}

/// Strips managed quick-launch actions from `target_path` if it exists.
pub fn clear_desktop_file_at(target_path: &Path) -> std::io::Result<()> {
    if !target_path.is_file() {
        return Ok(());
    }
    let existing = std::fs::read_to_string(target_path)?;
    let stripped = strip_quick_launch_actions(&existing);
    if stripped == existing {
        return Ok(());
    }
    pawsh_core::fs::atomic_write(target_path, stripped.as_bytes())
}

#[cfg(all(unix, not(target_os = "macos")))]
mod native {
    use super::{clear_desktop_file_at, sync_desktop_file_at};
    use crate::platform::{OsMenuSyncOutcome, OsMenuSyncRequest};
    use std::path::{Path, PathBuf};

    const SYSTEM_DESKTOP_FALLBACKS: &[&str] = &[
        "/usr/share/applications/pawsh.desktop",
        "/usr/local/share/applications/pawsh.desktop",
    ];

    fn resolve_user_desktop_file_path() -> Option<PathBuf> {
        if std::env::var_os("FLATPAK_ID").is_some() {
            return None;
        }
        if let Some(xdg) = std::env::var_os("XDG_DATA_HOME")
            && !xdg.is_empty()
        {
            return Some(
                PathBuf::from(xdg)
                    .join("applications")
                    .join("pawsh.desktop"),
            );
        }
        dirs::data_local_dir().map(|dir| dir.join("applications").join("pawsh.desktop"))
    }

    pub fn sync_desktop_quicklist(req: &OsMenuSyncRequest) -> OsMenuSyncOutcome {
        let Some(target_path) = resolve_user_desktop_file_path() else {
            return OsMenuSyncOutcome::default();
        };
        let exe_path = std::env::current_exe()
            .ok()
            .map_or_else(|| "pawsh".to_string(), |p| p.to_string_lossy().into_owned());
        let fallbacks: Vec<&Path> = SYSTEM_DESKTOP_FALLBACKS.iter().map(Path::new).collect();
        match sync_desktop_file_at(&target_path, &fallbacks, &exe_path, req) {
            Ok(()) => OsMenuSyncOutcome::default(),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %target_path.display(),
                    "failed to update Linux XDG desktop quicklist"
                );
                OsMenuSyncOutcome {
                    dismissed_ids: Vec::new(),
                    error: Some(err.to_string()),
                }
            }
        }
    }

    pub fn clear_desktop_quicklist() -> OsMenuSyncOutcome {
        let Some(target_path) = resolve_user_desktop_file_path() else {
            return OsMenuSyncOutcome::default();
        };
        match clear_desktop_file_at(&target_path) {
            Ok(()) => OsMenuSyncOutcome::default(),
            Err(err) => {
                tracing::warn!(
                    ?err,
                    path = %target_path.display(),
                    "failed to clear Linux XDG desktop quicklist"
                );
                OsMenuSyncOutcome {
                    dismissed_ids: Vec::new(),
                    error: Some(err.to_string()),
                }
            }
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
pub use native::{clear_desktop_quicklist, sync_desktop_quicklist};
