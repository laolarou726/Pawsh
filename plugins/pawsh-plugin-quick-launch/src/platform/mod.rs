//! Cross-platform OS taskbar & dock right-click menu backends:
//! - **Windows**: Win32 `ICustomDestinationList` Taskbar Jump List (`windows` crate COM).
//! - **macOS**: AppKit Dock Menu & Recent Documents (`gpui::App::set_dock_menu` / `add_recent_document`).
//! - **Linux**: Freedesktop XDG Desktop Entry `[Desktop Action ...]` quicklists.

pub mod linux;
pub mod macos;
pub mod windows;

use crate::i18n::QuickLaunchKey;
use crate::state::{
    LaunchConfigMenuItem, MAX_DESCRIPTION_CHARS, QuickLaunchEntry, QuickLaunchOpenBehavior,
    sanitize_single_line,
};
use gpui_kit::App;
use pawsh_core::{I18nSnapshot, Locale, truncate_chars};
use std::path::{Path, PathBuf};

/// Localized labels rendered inside native OS right-click taskbar/dock menus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsMenuLabels {
    pub locale: Locale,
    pub category_pinned: String,
    pub category_recent: String,
    pub category_launch_configs: String,
    pub launch_config_desc_template: String,
    pub launch_config_desc_with_summary_template: String,
    pub task_new_window: String,
    pub task_new_window_desc: String,
    pub task_new_tab: String,
    pub task_new_tab_desc: String,
    pub task_clear_history: String,
}

impl Default for OsMenuLabels {
    fn default() -> Self {
        Self {
            locale: Locale::En,
            category_pinned: "Pinned".to_string(),
            category_recent: "Recent Sessions".to_string(),
            category_launch_configs: "Launch Configs".to_string(),
            launch_config_desc_template: QuickLaunchKey::OsLaunchConfigDesc
                .resolve(Locale::En)
                .to_string(),
            launch_config_desc_with_summary_template: QuickLaunchKey::OsLaunchConfigDescWithSummary
                .resolve(Locale::En)
                .to_string(),
            task_new_window: "New Window".to_string(),
            task_new_window_desc: "Open a new Pawsh terminal window".to_string(),
            task_new_tab: "New Local Tab".to_string(),
            task_new_tab_desc: "Open a new local terminal tab in Pawsh".to_string(),
            task_clear_history: "Clear Recent History".to_string(),
        }
    }
}

impl OsMenuLabels {
    /// Resolves localized OS menu labels from Pawsh's active [`I18nSnapshot`].
    #[must_use]
    pub fn from_i18n(i18n: &I18nSnapshot) -> Self {
        let lookup = |key: QuickLaunchKey, fallback: &str| {
            let resolved = i18n.t(key.key());
            if resolved == key.key() || resolved.trim().is_empty() {
                fallback.to_string()
            } else {
                resolved.into_owned()
            }
        };
        let defaults = Self::default();
        Self {
            locale: i18n.locale(),
            category_pinned: lookup(QuickLaunchKey::OsCategoryPinned, &defaults.category_pinned),
            category_recent: lookup(QuickLaunchKey::OsCategoryRecent, &defaults.category_recent),
            category_launch_configs: lookup(
                QuickLaunchKey::OsCategoryLaunchConfigs,
                &defaults.category_launch_configs,
            ),
            launch_config_desc_template: lookup(
                QuickLaunchKey::OsLaunchConfigDesc,
                &defaults.launch_config_desc_template,
            ),
            launch_config_desc_with_summary_template: lookup(
                QuickLaunchKey::OsLaunchConfigDescWithSummary,
                &defaults.launch_config_desc_with_summary_template,
            ),
            task_new_window: lookup(QuickLaunchKey::OsTaskNewWindow, &defaults.task_new_window),
            task_new_window_desc: lookup(
                QuickLaunchKey::OsTaskNewWindowDesc,
                &defaults.task_new_window_desc,
            ),
            task_new_tab: lookup(QuickLaunchKey::OsTaskNewTab, &defaults.task_new_tab),
            task_new_tab_desc: lookup(
                QuickLaunchKey::OsTaskNewTabDesc,
                &defaults.task_new_tab_desc,
            ),
            task_clear_history: lookup(
                QuickLaunchKey::OsTaskClearHistory,
                &defaults.task_clear_history,
            ),
        }
    }

    /// Formats a localized OS tooltip/description for a launch config menu item via Fluent.
    #[must_use]
    pub fn format_launch_config_desc(&self, item: &LaunchConfigMenuItem) -> String {
        let raw = if item.description.trim().is_empty() {
            QuickLaunchKey::os_launch_config_desc(
                item.name.as_str(),
                item.tab_count,
                item.pane_count,
            )
            .format_static(self.locale)
        } else {
            QuickLaunchKey::os_launch_config_desc_with_summary(
                item.description.as_str(),
                item.tab_count,
                item.pane_count,
            )
            .format_static(self.locale)
        };
        truncate_chars(&sanitize_single_line(&raw), MAX_DESCRIPTION_CHARS)
    }
}

/// Complete self-contained snapshot passed to a platform backend to update the OS menu.
#[derive(Clone, Debug)]
pub struct OsMenuSyncRequest {
    pub enabled: bool,
    pub open_behavior: QuickLaunchOpenBehavior,
    pub show_quick_tasks: bool,
    pub entries: Vec<QuickLaunchEntry>,
    pub launch_configs: Vec<LaunchConfigMenuItem>,
    pub labels: OsMenuLabels,
    pub home_dir: Option<PathBuf>,
}

/// Outcome returned by a background OS menu synchronization call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OsMenuSyncOutcome {
    /// Entry IDs explicitly dismissed by the user in the OS menu (Windows Jump List
    /// "Remove from this list").
    pub dismissed_ids: Vec<String>,
    /// Optional diagnostic error message if the OS backend failed.
    pub error: Option<String>,
}

/// Executes OS menu sync on a background thread (Windows COM STA Jump List & Linux XDG `.desktop`).
#[must_use]
pub fn sync_os_menu_background(req: &OsMenuSyncRequest) -> OsMenuSyncOutcome {
    #[cfg(target_os = "windows")]
    {
        windows::sync_jump_list(req)
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::sync_desktop_quicklist(req)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = req;
        OsMenuSyncOutcome::default()
    }
}

/// Clears Pawsh's published OS quick-launch entries on a background thread (Windows & Linux).
#[must_use]
pub fn clear_os_menu_background() -> OsMenuSyncOutcome {
    #[cfg(target_os = "windows")]
    {
        windows::clear_jump_list()
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        linux::clear_desktop_quicklist()
    }
    #[cfg(target_os = "macos")]
    {
        OsMenuSyncOutcome::default()
    }
}

/// Executes main-thread OS menu sync (macOS AppKit `cx.set_dock_menu`).
pub fn sync_os_menu_main_thread(req: &OsMenuSyncRequest, cx: &App) {
    #[cfg(target_os = "macos")]
    {
        macos::apply_dock_menu(req, cx);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (req, cx);
    }
}

/// Clears main-thread OS menu state (macOS AppKit `cx.set_dock_menu(Vec::new())`).
pub fn clear_os_menu_main_thread(cx: &App) {
    #[cfg(target_os = "macos")]
    {
        macos::clear_dock_menu(cx);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cx;
    }
}

/// Registers a recently opened local directory with OS recents (macOS Dock Recent Documents).
pub fn note_recent_local_folder(path: &Path, cx: &App) {
    #[cfg(target_os = "macos")]
    {
        macos::note_recent_folder(path, cx);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (path, cx);
    }
}
