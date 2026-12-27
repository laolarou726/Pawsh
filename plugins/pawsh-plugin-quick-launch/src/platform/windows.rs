//! Windows Taskbar Jump List backend powered by Win32 `ICustomDestinationList` (`windows` crate).
//!
//! Pure link-planning and CLI-argument parsing helpers are compiled on every platform so unit tests
//! validate Jump List categories, disambiguation, and user-removal parsing across all targets.
//! The COM STA implementation runs strictly under `#[cfg(target_os = "windows")]` on a background
//! thread so Windows Shell I/O never blocks GPUI rendering.

use crate::platform::OsMenuSyncRequest;
use crate::state::{
    QuickLaunchOpenBehavior, duplicate_title_set, is_valid_entry_id,
    sanitize_launch_config_cli_name,
};
use pawsh_core::LOCAL_TRANSPORT_ID;
use std::path::Path;

/// Fallback AppUserModelID matching `pawsh-app`'s `PAWSH_APP_IDENTIFIER`.
pub const DEFAULT_WINDOWS_AUMID: &str = "dev.pawsh.terminal";

/// CLI flag passed inside Jump List `IShellLinkW` arguments to reopen a persisted entry.
pub const CLI_FLAG_OPEN_HISTORY: &str = "--open-history";

/// Icon kind assigned to a Windows Jump List `IShellLinkW` item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsJumpListIcon {
    /// Native Windows Explorer folder icon (`explorer.exe`, index 0) for local directories.
    Folder,
    /// Pawsh executable icon (`<current_exe>`, index 0) for remote sessions and quick tasks.
    App,
}

/// Planned Win32 `IShellLinkW` entry inside a Jump List category or Tasks group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsJumpListLink {
    pub title: String,
    pub description: String,
    pub arguments: String,
    pub icon: WindowsJumpListIcon,
    pub entry_id: Option<String>,
}

/// Named Jump List category (e.g. `"Pinned"`, `"Recent Sessions"`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsJumpListCategory {
    pub name: String,
    pub items: Vec<WindowsJumpListLink>,
}

/// Complete declarative plan rendered into `ICustomDestinationList`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsJumpListPlan {
    pub categories: Vec<WindowsJumpListCategory>,
    pub tasks: Vec<WindowsJumpListLink>,
}

impl WindowsJumpListPlan {
    /// Returns `true` when there are neither category items nor user tasks to publish.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.categories.iter().all(|c| c.items.is_empty()) && self.tasks.is_empty()
    }
}

/// Formats `IShellLinkW` command-line arguments to reopen a quick-launch history entry.
///
/// Both `ReuseWindow` and `NewWindow` pass `--reuse-instance --open-history <id>`:
/// - When Pawsh is already running, the IPC server forwards `--open-history <id>` to the active
///   instance, which opens either a new tab or a new GPUI window according to `open_behavior`.
/// - When Pawsh is closed, the cold-started process opens directly into the entry's `SessionTarget`.
#[must_use]
pub fn format_windows_open_history_args(
    _open_behavior: QuickLaunchOpenBehavior,
    entry_id: &str,
) -> String {
    format!("--reuse-instance {CLI_FLAG_OPEN_HISTORY} {entry_id}")
}

/// Extracts a valid 16-char lowercase hex quick-launch entry ID from a Jump List `IShellLinkW`
/// argument string (used to detect items the user removed via `"Remove from this list"`).
#[must_use]
pub fn parse_open_history_id_from_args(args: &str) -> Option<String> {
    let mut tokens = args.split_whitespace();
    while let Some(tok) = tokens.next() {
        let cleaned = tok.trim_matches('"');
        if cleaned == CLI_FLAG_OPEN_HISTORY {
            let next = tokens.next()?.trim_matches('"');
            return is_valid_entry_id(next).then(|| next.to_string());
        }
        if let Some(rest) = cleaned.strip_prefix("--open-history=") {
            let candidate = rest.trim_matches('"');
            return is_valid_entry_id(candidate).then(|| candidate.to_string());
        }
    }
    None
}

/// Quotes a single command-line argument following Win32 `CommandLineToArgvW` / Microsoft CRT
/// escaping rules so arbitrary characters (`"`, `\`, whitespace, `;`, `&`, `$`, `%`) are passed
/// verbatim as one argv token without injection or argument splitting.
#[must_use]
pub fn escape_windows_cmdline_arg(arg: &str) -> String {
    let needs_quotes = arg.is_empty()
        || arg
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '"' | '&' | '|' | '<' | '>' | '^' | '%'));
    if !needs_quotes {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 4);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        if ch == '\\' {
            backslashes += 1;
        } else if ch == '"' {
            for _ in 0..=(backslashes * 2) {
                out.push('\\');
            }
            out.push('"');
            backslashes = 0;
        } else {
            for _ in 0..backslashes {
                out.push('\\');
            }
            backslashes = 0;
            out.push(ch);
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

/// Formats Win32 `IShellLinkW` arguments for invoking `pawsh cli launch -- <name>` safely.
///
/// The `--` separator prevents launch config names starting with `-` (such as `--repo=...`) from
/// ever being interpreted as CLI options.
#[must_use]
pub fn format_windows_launch_config_args(name: &str) -> Option<String> {
    format_windows_launch_config_args_with_repo(name, None)
}

/// Formats Win32 `IShellLinkW` arguments for invoking either a global user config
/// (`cli launch -- <name>`) or a project-workspace config (`cli launch --repo <repo> -- <name>`)
/// so Jump List entries continue working across Pawsh restarts without shadowing.
#[must_use]
pub fn format_windows_launch_config_args_with_repo(
    name: &str,
    repo_root: Option<&Path>,
) -> Option<String> {
    let clean = sanitize_launch_config_cli_name(name)?;
    let escaped_name = escape_windows_cmdline_arg(&clean);
    if let Some(root) = repo_root {
        let raw_root = root.to_string_lossy();
        if raw_root.trim().is_empty() || raw_root.chars().any(char::is_control) {
            return None;
        }
        let escaped_repo = escape_windows_cmdline_arg(&raw_root);
        return Some(format!(
            "cli launch --repo {escaped_repo} -- {escaped_name}"
        ));
    }
    Some(format!("cli launch -- {escaped_name}"))
}

/// Builds the platform-independent Jump List plan from an [`OsMenuSyncRequest`].
#[must_use]
pub fn build_windows_jump_list_plan(req: &OsMenuSyncRequest) -> WindowsJumpListPlan {
    if !req.enabled {
        return WindowsJumpListPlan::default();
    }

    let dup_titles = duplicate_title_set(&req.entries);
    let home_dir = req.home_dir.as_deref();

    let mut pinned_links = Vec::new();
    let mut recent_links = Vec::new();

    for entry in &req.entries {
        let disambiguate = dup_titles.contains(&entry.title.trim().to_ascii_lowercase());
        let title = entry.os_menu_title(disambiguate, home_dir);
        let description = entry.os_description();
        let arguments = format_windows_open_history_args(req.open_behavior, &entry.id);
        let icon = if entry.transport_id == LOCAL_TRANSPORT_ID && entry.local_dir_path().is_some() {
            WindowsJumpListIcon::Folder
        } else {
            WindowsJumpListIcon::App
        };
        let link = WindowsJumpListLink {
            title,
            description,
            arguments,
            icon,
            entry_id: Some(entry.id.clone()),
        };
        if entry.pinned {
            pinned_links.push(link);
        } else {
            recent_links.push(link);
        }
    }

    let mut categories = Vec::new();
    let launch_links: Vec<WindowsJumpListLink> = req
        .launch_configs
        .iter()
        .filter_map(|cfg| {
            let arguments =
                format_windows_launch_config_args_with_repo(&cfg.name, cfg.repo_root.as_deref())?;
            Some(WindowsJumpListLink {
                title: cfg.os_menu_label(),
                description: req.labels.format_launch_config_desc(cfg),
                arguments,
                icon: WindowsJumpListIcon::App,
                entry_id: None,
            })
        })
        .collect();
    if !launch_links.is_empty() {
        categories.push(WindowsJumpListCategory {
            name: req.labels.category_launch_configs.clone(),
            items: launch_links,
        });
    }
    if !pinned_links.is_empty() {
        categories.push(WindowsJumpListCategory {
            name: req.labels.category_pinned.clone(),
            items: pinned_links,
        });
    }
    if !recent_links.is_empty() {
        categories.push(WindowsJumpListCategory {
            name: req.labels.category_recent.clone(),
            items: recent_links,
        });
    }

    let mut tasks = Vec::new();
    if req.show_quick_tasks {
        tasks.push(WindowsJumpListLink {
            title: req.labels.task_new_window.clone(),
            description: req.labels.task_new_window_desc.clone(),
            arguments: "--new-instance".to_string(),
            icon: WindowsJumpListIcon::App,
            entry_id: None,
        });
        tasks.push(WindowsJumpListLink {
            title: req.labels.task_new_tab.clone(),
            description: req.labels.task_new_tab_desc.clone(),
            arguments: "--reuse-instance".to_string(),
            icon: WindowsJumpListIcon::App,
            entry_id: None,
        });
    }

    WindowsJumpListPlan { categories, tasks }
}

#[cfg(target_os = "windows")]
mod native {
    use super::{
        DEFAULT_WINDOWS_AUMID, WindowsJumpListIcon, WindowsJumpListLink, WindowsJumpListPlan,
        build_windows_jump_list_plan, parse_open_history_id_from_args,
    };
    use crate::platform::{OsMenuSyncOutcome, OsMenuSyncRequest};
    use std::collections::HashSet;
    use windows::Win32::Foundation::{PROPERTYKEY, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
    use windows::Win32::UI::Shell::{
        DestinationList, EnumerableObjectCollection, GetCurrentProcessExplicitAppUserModelID,
        ICustomDestinationList, IShellLinkW, ShellLink,
    };
    use windows::core::{GUID, HSTRING, Interface};

    /// Win32 `PKEY_Title` (`{F29F85E0-4FF9-1068-AB91-08002B27B3D9}`, pid 2).
    const PKEY_TITLE: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xf29f_85e0_4ff9_1068_ab91_0800_2b27_b3d9),
        pid: 2,
    };

    /// RAII guard ensuring COM STA initialization on background worker threads is paired with
    /// `CoUninitialize` strictly when `CoInitializeEx` succeeded.
    struct ComApartmentGuard {
        should_uninitialize: bool,
    }

    impl ComApartmentGuard {
        fn enter_sta() -> Result<Self, String> {
            // SAFETY: Standard Win32 COM initialization for the current worker thread with null
            // reserved pointer and `COINIT_APARTMENTTHREADED`.
            let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            if hr == S_OK || hr == S_FALSE {
                Ok(Self {
                    should_uninitialize: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                // Thread already initialized COM in another apartment model; do not call
                // `CoUninitialize` because this guard did not acquire a COM refcount.
                Ok(Self {
                    should_uninitialize: false,
                })
            } else {
                Err(format!("CoInitializeEx failed: {hr:?}"))
            }
        }
    }

    impl Drop for ComApartmentGuard {
        fn drop(&mut self) {
            if self.should_uninitialize {
                // SAFETY: Balanced with the successful `CoInitializeEx` call on the same thread.
                unsafe { CoUninitialize() };
            }
        }
    }

    /// Queries the current process's explicit AppUserModelID (set by GPUI via `cx.set_app_identity`),
    /// falling back to `dev.pawsh.terminal`.
    fn resolve_current_process_aumid() -> String {
        // SAFETY: `GetCurrentProcessExplicitAppUserModelID` returns a CoTaskMem-allocated UTF-16
        // string on success, which we decode and immediately free with `CoTaskMemFree`.
        let result = unsafe { GetCurrentProcessExplicitAppUserModelID() };
        match result {
            Ok(pwstr) => {
                let decoded = if pwstr.is_null() {
                    String::new()
                } else {
                    // SAFETY: `pwstr` is non-null and NUL-terminated per Win32 contract.
                    unsafe { pwstr.to_string().unwrap_or_default() }
                };
                if !pwstr.is_null() {
                    // SAFETY: `pwstr` was allocated by `GetCurrentProcessExplicitAppUserModelID`.
                    unsafe { CoTaskMemFree(Some(pwstr.0.cast())) };
                }
                if decoded.trim().is_empty() {
                    DEFAULT_WINDOWS_AUMID.to_string()
                } else {
                    decoded
                }
            }
            Err(_) => DEFAULT_WINDOWS_AUMID.to_string(),
        }
    }

    fn extract_removed_entry_ids(removed: &IObjectArray) -> Vec<String> {
        // SAFETY: `removed` is a valid COM `IObjectArray` returned by `BeginList`.
        let count = unsafe { removed.GetCount().unwrap_or(0) };
        let mut ids = Vec::new();
        let mut arg_buf = [0u16; 1024];

        for idx in 0..count {
            // SAFETY: `idx < count` and `IShellLinkW` is queried safely via `QueryInterface`.
            let Ok(link) = (unsafe { removed.GetAt::<IShellLinkW>(idx) }) else {
                continue;
            };
            arg_buf.fill(0);
            // SAFETY: `arg_buf` is a writable UTF-16 buffer of length 1024.
            if unsafe { link.GetArguments(&mut arg_buf) }.is_err() {
                continue;
            }
            let nul_pos = arg_buf
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(arg_buf.len());
            let decoded = String::from_utf16_lossy(&arg_buf[..nul_pos]);
            if let Some(id) = parse_open_history_id_from_args(&decoded)
                && !ids.iter().any(|existing| existing == &id)
            {
                ids.push(id);
            }
        }
        ids
    }

    /// Executes Win32 COM STA work on a dedicated short-lived OS thread rather than GPUI's shared
    /// Windows system threadpool, guaranteeing every COM interface is released before
    /// `CoUninitialize` without polluting threadpool COM apartment state.
    fn run_in_dedicated_sta_thread<T: Send + 'static>(
        f: impl FnOnce() -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let handle = std::thread::Builder::new()
            .name("pawsh-win-jumplist".to_string())
            .spawn(move || {
                let _com = ComApartmentGuard::enter_sta()?;
                f()
            })
            .map_err(|err| format!("failed to spawn Windows Jump List STA thread: {err}"))?;
        handle
            .join()
            .map_err(|_| "Windows Jump List STA thread panicked".to_string())?
    }

    fn create_shell_link(
        exe_path: &HSTRING,
        spec: &WindowsJumpListLink,
    ) -> windows::core::Result<IShellLinkW> {
        // SAFETY: COM is initialized on the current dedicated STA thread; `PROPVARIANT::from(&str)`
        // allocates an OLE-owned `VT_BSTR` whose `Drop` cleanly invokes `PropVariantClear` without
        // aliasing Rust heap memory.
        unsafe {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(exe_path)?;
            link.SetArguments(&HSTRING::from(spec.arguments.as_str()))?;
            link.SetDescription(&HSTRING::from(spec.description.as_str()))?;
            match spec.icon {
                WindowsJumpListIcon::Folder => {
                    link.SetIconLocation(&HSTRING::from("explorer.exe"), 0)?;
                }
                WindowsJumpListIcon::App => {
                    link.SetIconLocation(exe_path, 0)?;
                }
            }

            let store: IPropertyStore = link.cast()?;
            let propvar = PROPVARIANT::from(spec.title.as_str());
            let pkey = PKEY_TITLE;
            store.SetValue(&raw const pkey, &raw const propvar)?;
            store.Commit()?;
            Ok(link)
        }
    }

    fn apply_plan_on_sta(plan: &WindowsJumpListPlan) -> Result<Vec<String>, String> {
        let exe_path_os = std::env::current_exe()
            .map_err(|err| format!("failed to resolve current_exe: {err}"))?;
        let exe_hstr = HSTRING::from(exe_path_os.as_os_str());
        let aumid = resolve_current_process_aumid();
        let aumid_hstr = HSTRING::from(aumid.as_str());

        // SAFETY: Dedicated COM STA apartment is active on this thread; `BeginList` / `CommitList`
        // / `AbortList` strictly follow Win32 `ICustomDestinationList` transaction rules.
        unsafe {
            let list: ICustomDestinationList =
                CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)
                    .map_err(|err| format!("CoCreateInstance(DestinationList) failed: {err}"))?;
            list.SetAppID(&aumid_hstr)
                .map_err(|err| format!("ICustomDestinationList::SetAppID failed: {err}"))?;

            let mut min_slots: u32 = 0;
            let removed: IObjectArray = list
                .BeginList(&raw mut min_slots)
                .map_err(|err| format!("ICustomDestinationList::BeginList failed: {err}"))?;

            let dismissed_ids = extract_removed_entry_ids(&removed);
            let dismissed_set: HashSet<&str> = dismissed_ids.iter().map(String::as_str).collect();

            let build_result: Result<(), String> = (|| {
                if min_slots > 0 {
                    for category in &plan.categories {
                        let collection: IObjectCollection = CoCreateInstance(
                            &EnumerableObjectCollection,
                            None,
                            CLSCTX_INPROC_SERVER,
                        )
                        .map_err(|err| {
                            format!("CoCreateInstance(EnumerableObjectCollection) failed: {err}")
                        })?;

                        let mut added = 0u32;
                        for item in &category.items {
                            if let Some(ref id) = item.entry_id
                                && dismissed_set.contains(id.as_str())
                            {
                                continue;
                            }
                            let link = create_shell_link(&exe_hstr, item).map_err(|err| {
                                format!("create_shell_link('{}') failed: {err}", item.title)
                            })?;
                            collection.AddObject(&link).map_err(|err| {
                                format!("IObjectCollection::AddObject failed: {err}")
                            })?;
                            added = added.saturating_add(1);
                        }

                        if added > 0 {
                            let array: IObjectArray = collection.cast().map_err(|err| {
                                format!("IObjectCollection->IObjectArray cast failed: {err}")
                            })?;
                            list.AppendCategory(&HSTRING::from(category.name.as_str()), &array)
                                .map_err(|err| {
                                    format!(
                                        "ICustomDestinationList::AppendCategory('{}') failed: {err}",
                                        category.name
                                    )
                                })?;
                        }
                    }
                }

                if !plan.tasks.is_empty() {
                    let tasks: IObjectCollection =
                        CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)
                            .map_err(|err| {
                            format!("CoCreateInstance(EnumerableObjectCollection) failed: {err}")
                        })?;
                    for task in &plan.tasks {
                        let link = create_shell_link(&exe_hstr, task).map_err(|err| {
                            format!("create_shell_link(task '{}') failed: {err}", task.title)
                        })?;
                        tasks.AddObject(&link).map_err(|err| {
                            format!("IObjectCollection::AddObject(task) failed: {err}")
                        })?;
                    }
                    let array: IObjectArray = tasks.cast().map_err(|err| {
                        format!("IObjectCollection->IObjectArray(tasks) cast failed: {err}")
                    })?;
                    list.AddUserTasks(&array).map_err(|err| {
                        format!("ICustomDestinationList::AddUserTasks failed: {err}")
                    })?;
                }

                list.CommitList()
                    .map_err(|err| format!("ICustomDestinationList::CommitList failed: {err}"))?;
                Ok(())
            })();

            if let Err(err) = build_result {
                let _ = list.AbortList();
                return Err(err);
            }

            Ok(dismissed_ids)
        }
    }

    fn apply_plan(plan: &WindowsJumpListPlan) -> Result<Vec<String>, String> {
        let plan_owned = plan.clone();
        run_in_dedicated_sta_thread(move || apply_plan_on_sta(&plan_owned))
    }

    pub fn sync_jump_list(req: &OsMenuSyncRequest) -> OsMenuSyncOutcome {
        if !req.enabled {
            return clear_jump_list();
        }
        let plan = build_windows_jump_list_plan(req);
        if plan.is_empty() {
            return clear_jump_list();
        }
        match apply_plan(&plan) {
            Ok(dismissed_ids) => OsMenuSyncOutcome {
                dismissed_ids,
                error: None,
            },
            Err(err) => {
                tracing::warn!(%err, "failed to synchronize Windows Taskbar Jump List");
                OsMenuSyncOutcome {
                    dismissed_ids: Vec::new(),
                    error: Some(err),
                }
            }
        }
    }

    pub fn clear_jump_list() -> OsMenuSyncOutcome {
        let res = run_in_dedicated_sta_thread(|| {
            let aumid = resolve_current_process_aumid();
            let aumid_hstr = HSTRING::from(aumid.as_str());

            // SAFETY: Dedicated COM STA apartment is active on this thread.
            unsafe {
                CoCreateInstance::<_, ICustomDestinationList>(
                    &DestinationList,
                    None,
                    CLSCTX_INPROC_SERVER,
                )
                .and_then(|list| list.DeleteList(&aumid_hstr))
                .map_err(|err| err.to_string())
            }
        });
        if let Err(err) = res {
            tracing::debug!(%err, "ICustomDestinationList::DeleteList returned error (list may already be empty)");
        }
        OsMenuSyncOutcome::default()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn create_shell_link_sets_title_via_ole_propvariant_without_heap_corruption() {
            let exe_path_os = std::env::current_exe().expect("current_exe");
            let specs = vec![
                WindowsJumpListLink {
                    title: "New Window".to_string(),
                    description: "Open a new Pawsh terminal window".to_string(),
                    arguments: "--new-instance".to_string(),
                    icon: WindowsJumpListIcon::App,
                    entry_id: None,
                },
                WindowsJumpListLink {
                    title: "Pawsh — 工作区 🚀".to_string(),
                    description: "Local workspace folder".to_string(),
                    arguments: "--reuse-instance --open-history 0123456789abcdef".to_string(),
                    icon: WindowsJumpListIcon::Folder,
                    entry_id: Some("0123456789abcdef".to_string()),
                },
            ];

            run_in_dedicated_sta_thread(move || {
                let exe_hstr = HSTRING::from(exe_path_os.as_os_str());
                // Exercise repeated creation & drop cycles to catch any PROPVARIANT allocator
                // mismatch or double-free immediately.
                for _ in 0..16 {
                    for spec in &specs {
                        let link = create_shell_link(&exe_hstr, spec)
                            .map_err(|err| format!("create_shell_link failed: {err}"))?;
                        // SAFETY: `link` is a live COM `IShellLinkW` on this STA thread; `GetValue`
                        // returns an owned `PROPVARIANT` cleared cleanly on drop.
                        let stored_title = unsafe {
                            let store: IPropertyStore = link
                                .cast()
                                .map_err(|err| format!("cast IPropertyStore failed: {err}"))?;
                            let pkey = PKEY_TITLE;
                            let val = store
                                .GetValue(&raw const pkey)
                                .map_err(|err| format!("GetValue(PKEY_TITLE) failed: {err}"))?;
                            val.to_string()
                        };
                        if stored_title != spec.title {
                            return Err(format!(
                                "PKEY_TITLE mismatch: expected {:?}, got {:?}",
                                spec.title, stored_title
                            ));
                        }
                    }
                }
                Ok(())
            })
            .expect("Windows IShellLinkW PROPVARIANT roundtrip must succeed cleanly");
        }
    }
}

#[cfg(target_os = "windows")]
pub use native::{clear_jump_list, sync_jump_list};
