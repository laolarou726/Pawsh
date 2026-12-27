//! macOS Dock Menu & Recent Documents backend (`gpui::App::set_dock_menu` & `add_recent_document`).
//!
//! Menu construction is pure and compiled on all platforms so unit tests verify ordering,
//! separators, and dynamic command IDs everywhere; actual AppKit calls are guarded strictly under
//! `#[cfg(target_os = "macos")]` so Windows Jump Lists are never clobbered by GPUI's dock menu API.

use crate::platform::OsMenuSyncRequest;
use gpui_kit::MenuItem;
use pawsh_plugin_api::encode_launch_config_command_id;
use pawsh_ui::DispatchPluginCommand;

/// Dynamic plugin command prefix routed by Core's `invoke_command` directly to `pawsh.quick_launch`.
pub const CMD_OPEN_PREFIX: &str = "pawsh.quick_launch:open:";

/// Built-in Core command ID for opening a new Pawsh window.
pub const CMD_CORE_NEW_WINDOW: &str = "core.new_window";

/// Built-in Core command ID for opening a new local terminal tab.
pub const CMD_CORE_NEW_TAB: &str = "core.new_tab";

/// Command ID owned by `pawsh.quick_launch` to clear quick-launch history.
pub const CMD_CLEAR_HISTORY: &str = "quick_launch.clear_history";

/// Builds the GPUI [`MenuItem`] list published to the macOS Dock icon right-click menu.
#[must_use]
pub fn build_dock_menu_items(req: &OsMenuSyncRequest) -> Vec<MenuItem> {
    if !req.enabled {
        return Vec::new();
    }

    let home_dir = req.home_dir.as_deref();
    let pinned: Vec<_> = req.entries.iter().filter(|e| e.pinned).collect();
    let recent: Vec<_> = req.entries.iter().filter(|e| !e.pinned).collect();

    let mut items = Vec::new();

    for cfg in &req.launch_configs {
        let label = format!("▸ {}", cfg.os_menu_label());
        items.push(MenuItem::action(
            label,
            DispatchPluginCommand {
                command_id: encode_launch_config_command_id(&cfg.name, cfg.repo_root.as_deref()),
            },
        ));
    }

    if !req.launch_configs.is_empty() && (!pinned.is_empty() || !recent.is_empty()) {
        items.push(MenuItem::separator());
    }

    for entry in &pinned {
        let label = format!("★ {}", entry.os_flat_menu_label(home_dir));
        items.push(MenuItem::action(
            label,
            DispatchPluginCommand {
                command_id: format!("{CMD_OPEN_PREFIX}{}", entry.id),
            },
        ));
    }

    if !pinned.is_empty() && !recent.is_empty() {
        items.push(MenuItem::separator());
    }

    for entry in &recent {
        let label = entry.os_flat_menu_label(home_dir);
        items.push(MenuItem::action(
            label,
            DispatchPluginCommand {
                command_id: format!("{CMD_OPEN_PREFIX}{}", entry.id),
            },
        ));
    }

    if req.show_quick_tasks {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::action(
            req.labels.task_new_window.clone(),
            DispatchPluginCommand {
                command_id: CMD_CORE_NEW_WINDOW.to_string(),
            },
        ));
        items.push(MenuItem::action(
            req.labels.task_new_tab.clone(),
            DispatchPluginCommand {
                command_id: CMD_CORE_NEW_TAB.to_string(),
            },
        ));
    }

    if !req.entries.is_empty() {
        if !items.is_empty() {
            items.push(MenuItem::separator());
        }
        items.push(MenuItem::action(
            req.labels.task_clear_history.clone(),
            DispatchPluginCommand {
                command_id: CMD_CLEAR_HISTORY.to_string(),
            },
        ));
    }

    items
}

#[cfg(target_os = "macos")]
mod native {
    use super::build_dock_menu_items;
    use crate::platform::OsMenuSyncRequest;
    use gpui_kit::App;
    use std::path::Path;

    pub fn apply_dock_menu(req: &OsMenuSyncRequest, cx: &App) {
        cx.set_dock_menu(build_dock_menu_items(req));
    }

    pub fn clear_dock_menu(cx: &App) {
        cx.set_dock_menu(Vec::new());
    }

    pub fn note_recent_folder(path: &Path, cx: &App) {
        if path.is_dir() {
            cx.add_recent_document(path);
        }
    }
}

#[cfg(target_os = "macos")]
pub use native::{apply_dock_menu, clear_dock_menu, note_recent_folder};
