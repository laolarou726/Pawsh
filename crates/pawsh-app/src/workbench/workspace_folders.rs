//! Workspace state persistence, recent workspace folders, working-directory/log-directory
//! pickers, remembered window bounds persistence, and close-confirmation session collection.

use super::close_confirm::CloseConfirmIntent;
use super::workspace_persistence::{
    capture_normal_window_size, capture_window_snapshot, persisted_bounds_from_window,
    unix_epoch_ms,
};
use super::{
    PawshWorkbench, close_confirm, other_workbench_windows, state, titlebar, workspace_persistence,
};
use crate::i18n::{AppSettingsKey, WorkbenchKey};
use crate::workspace_hub::AppSharedContext;
use gpui_kit::{AnyWindowHandle, BorrowAppContext, Context, PathPromptOptions, Window, px, size};
use pawsh_components::TextEditState;
use pawsh_config::{NewSessionWorkingDirMode, TerminalSettings, normalize_workspace_folder_path};
use pawsh_core::{SessionId, SessionNotice, SessionTarget, SplitDirection, WindowId};
use pawsh_plugin_api::{OverlayId, TabOrganizationProvider};
use pawsh_ui::I18nUiExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

fn collect_persisted_layout_pane_keys(
    node: &pawsh_config::PersistedLayoutNode,
    out: &mut std::collections::HashSet<String>,
) {
    match node {
        pawsh_config::PersistedLayoutNode::Leaf { pane_key, .. } => {
            out.insert(pane_key.clone());
        }
        pawsh_config::PersistedLayoutNode::Split { first, second, .. } => {
            collect_persisted_layout_pane_keys(first, out);
            collect_persisted_layout_pane_keys(second, out);
        }
    }
}

fn collect_workspace_pane_keys(
    ws: &pawsh_config::WorkspaceState,
) -> std::collections::HashSet<String> {
    let mut keys = std::collections::HashSet::new();
    for win in &ws.windows {
        for tab in &win.tabs {
            collect_persisted_layout_pane_keys(&tab.layout, &mut keys);
        }
    }
    keys
}

impl PawshWorkbench {
    /// Captures and debounced-persists workspace state (`workspace.json`) when enabled (`P0.6`).
    pub(super) fn schedule_workspace_state_save(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if !self.state.config.workspace.restore_workspace || self.chrome.ephemeral_exec_window {
            return;
        }
        let bounds = self.state.config.workspace.restore_window_bounds.then(|| {
            if self.chrome.quake_controller.visor_active
                && let Some(saved) = self.chrome.quake_controller.saved_normal_bounds
            {
                saved
            } else {
                persisted_bounds_from_window(window)
            }
        });
        let tab_org = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|p| p.snapshot());
        let snap = capture_window_snapshot(&self.state, bounds, tab_org.as_ref());
        self.services
            .workspace_hub
            .update_window_snapshot(self.state.window_id, snap);

        let ws = self
            .services
            .workspace_hub
            .collect_workspace_state(self.state.window_id, unix_epoch_ms());
        let store = self.state.config_store.clone();
        let sb_dir = super::scrollback_persistence::scrollback_dir(store.root_dir());
        let persist_sb = self.state.config.workspace.persist_scrollback;
        let sb_max_lines = self.state.config.workspace.effective_scrollback_max_lines();
        let sb_encrypt = self.state.config.workspace.encrypt_scrollback;
        let sb_handles: Vec<(String, pawsh_term::worker::SessionWorkerHandle)> = if persist_sb {
            self.collect_live_scrollback_handles()
        } else {
            Vec::new()
        };
        self.services.workspace_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            let sb_error = cx
                .background_executor()
                .spawn(async move {
                    if let Err(err) = store.save_workspace_state(&ws) {
                        tracing::warn!(%err, "failed to persist workspace.json");
                    }
                    if !persist_sb {
                        return None;
                    }
                    let system_store = super::scrollback_persistence::SystemScrollbackKeyStore;
                    let key_store =
                        super::scrollback_persistence::BatchCachedKeyStore::with_process_cache(
                            &system_store,
                        );
                    let mut live_keys = collect_workspace_pane_keys(&ws);
                    let mut first_err: Option<String> = None;
                    for (pane_key, worker) in sb_handles {
                        let ansi = worker.export_scrollback_tail_ansi(sb_max_lines);
                        live_keys.insert(pane_key.clone());
                        if let Err(err) = super::scrollback_persistence::save_pane_scrollback(
                            &sb_dir,
                            &pane_key,
                            &ansi,
                            sb_max_lines,
                            sb_encrypt,
                            &key_store,
                        ) {
                            tracing::warn!(
                                pane_key = %pane_key,
                                %err,
                                "failed to persist pane scrollback"
                            );
                            if first_err.is_none() {
                                first_err = Some(err.to_string());
                            }
                        }
                    }
                    super::scrollback_persistence::prune_scrollback_dir(&sb_dir, &live_keys);
                    first_err
                })
                .await;
            if let Some(err_msg) = sb_error {
                let _ = this.update(cx, |wb, cx| {
                    if let Some(sid) = wb.state.active_session_meta().map(|meta| meta.id) {
                        let msg = if pawsh_core::current_locale() == pawsh_core::Locale::ZhCn {
                            format!("保存滚动历史失败：{err_msg}")
                        } else {
                            format!("Failed to persist scrollback: {err_msg}")
                        };
                        wb.show_session_notice(sid, SessionNotice::warning(msg, 6_000), cx);
                    }
                });
            }
        }));
    }

    fn collect_live_scrollback_handles(
        &self,
    ) -> Vec<(String, pawsh_term::worker::SessionWorkerHandle)> {
        let mut out = Vec::new();
        for tab in &self.state.tabs {
            if tab.is_plugin_view() {
                continue;
            }
            for (pane_id, session_id) in tab.terminal_leaves() {
                if let Some(worker) = self.sessions.manager.get(session_id) {
                    out.push((format!("pane-{}", pane_id.as_u64()), worker.clone()));
                }
            }
        }
        out
    }

    pub(super) fn flush_workspace_state_sync(&mut self, window: &Window) {
        self.flush_remembered_window_size_sync(Some(window));
        self.flush_recent_workspaces_sync();
        if !self.state.config.workspace.restore_workspace {
            return;
        }
        let bounds = self.state.config.workspace.restore_window_bounds.then(|| {
            if self.chrome.quake_controller.visor_active
                && let Some(saved) = self.chrome.quake_controller.saved_normal_bounds
            {
                saved
            } else {
                persisted_bounds_from_window(window)
            }
        });
        let tab_org = self
            .services
            .plugin_host
            .services()
            .get::<Arc<dyn TabOrganizationProvider>>()
            .map(|p| p.snapshot());
        let snap = capture_window_snapshot(&self.state, bounds, tab_org.as_ref());
        self.services
            .workspace_hub
            .update_window_snapshot(self.state.window_id, snap);
        let ws = self
            .services
            .workspace_hub
            .collect_workspace_state(self.state.window_id, unix_epoch_ms());
        if let Err(err) = self.state.config_store.save_workspace_state(&ws) {
            tracing::warn!(%err, "failed to flush workspace.json before close");
        }
        if self.state.config.workspace.persist_scrollback {
            let sb_dir =
                super::scrollback_persistence::scrollback_dir(self.state.config_store.root_dir());
            let sb_max_lines = self.state.config.workspace.effective_scrollback_max_lines();
            let sb_encrypt = self.state.config.workspace.encrypt_scrollback;
            let cached_only = if sb_encrypt {
                if let Some(store) =
                    super::scrollback_persistence::CachedOnlyKeyStore::from_process_cache()
                {
                    Some(store)
                } else {
                    tracing::warn!(
                        "skipping encrypted scrollback close-flush: OS keychain key not cached off-thread yet"
                    );
                    None
                }
            } else {
                None
            };
            if !sb_encrypt || cached_only.is_some() {
                let fallback_plain = super::scrollback_persistence::SystemScrollbackKeyStore;
                let key_store: &dyn super::scrollback_persistence::ScrollbackKeyStore =
                    match cached_only.as_ref() {
                        Some(cached) => cached,
                        None => &fallback_plain,
                    };
                let handles = self.collect_live_scrollback_handles();
                let mut live_keys = collect_workspace_pane_keys(&ws);
                for (pane_key, worker) in handles {
                    let ansi = worker.export_scrollback_tail_ansi(sb_max_lines);
                    live_keys.insert(pane_key.clone());
                    if let Err(err) = super::scrollback_persistence::save_pane_scrollback(
                        &sb_dir,
                        &pane_key,
                        &ansi,
                        sb_max_lines,
                        sb_encrypt,
                        key_store,
                    ) {
                        tracing::warn!(
                            pane_key = %pane_key,
                            %err,
                            "failed to flush pane scrollback before close"
                        );
                    }
                }
                super::scrollback_persistence::prune_scrollback_dir(&sb_dir, &live_keys);
            }
        }
    }

    /// Records a local workspace folder as opened with Pawsh, keeping pinned folders anchored
    /// and retaining the last 6 unpinned workspace folders, synced across all open windows.
    pub fn record_recent_workspace_folder(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let resolved = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
        let raw = resolved.to_string_lossy();
        if self
            .state
            .recent_workspaces
            .record_opened(&raw, unix_epoch_ms())
        {
            self.publish_and_save_recent_workspaces(cx);
        }
    }

    /// Toggles the starred (pinned) state for a saved workspace folder without closing the menu.
    pub fn toggle_workspace_folder_pin(&mut self, raw_path: &str, cx: &mut Context<Self>) {
        if self
            .state
            .recent_workspaces
            .toggle_pin(raw_path, unix_epoch_ms())
            .is_some()
        {
            self.publish_and_save_recent_workspaces(cx);
            cx.notify();
        }
    }

    /// Resolves the active local terminal pane's current working directory if it exists on disk.
    pub fn active_local_working_dir(&self, cx: &Context<Self>) -> Option<PathBuf> {
        let (pane_id, session_id) = self.state.active_pane_and_session()?;
        let meta = self.state.sessions.get(&session_id)?;
        if !meta.target.is_local() {
            return None;
        }

        if let Some(pane) = self.sessions.pane_views.get(&pane_id) {
            let pane_ref = pane.read(cx);
            if let Some(osc_cwd) = pane_ref.snapshot().cwd.as_deref()
                && let Some(clean) =
                    workspace_persistence::resolve_existing_cwd_dir(Path::new(osc_cwd))
            {
                return Some(clean);
            }
            if let Some(os_cwd) = pane_ref.cached_working_directory()
                && let Some(clean) =
                    workspace_persistence::resolve_existing_cwd_dir(Path::new(os_cwd.as_ref()))
            {
                return Some(clean);
            }
        }

        if let Some(meta_cwd) = meta.cwd.as_deref()
            && let Some(clean) =
                workspace_persistence::resolve_existing_cwd_dir(Path::new(meta_cwd))
        {
            return Some(clean);
        }

        meta.target
            .as_local_config()
            .and_then(|cfg| cfg.working_dir)
            .and_then(|dir| workspace_persistence::resolve_existing_cwd_dir(&dir))
    }

    pub(super) fn launch_local_target(
        &mut self,
        target: &SessionTarget,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(direction) = split
            && let Some((pane_id, _)) = self.state.active_pane_and_session()
        {
            self.split_pane_with_target(pane_id, direction, target, window, cx);
        } else {
            self.open_new_tab(target, window, cx);
        }
    }

    /// Opens a local terminal target (default profile when `base_target` is `None`) rooted at
    /// `path` in a new tab or split pane, recording the folder in Recent Workspaces.
    pub fn open_local_target_in_folder(
        &mut self,
        base_target: Option<SessionTarget>,
        path: &Path,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }

        let Some(clean_dir) = workspace_persistence::resolve_existing_cwd_dir(path) else {
            let i18n = self.i18n_snapshot();
            let display = path.to_string_lossy();
            let msg = i18n.fmt(WorkbenchKey::workspace_folders_missing(display.as_ref()));
            let notice_sid = self
                .state
                .active_pane_and_session()
                .map_or_else(SessionId::new, |(_, sid)| sid);
            self.show_session_notice(notice_sid, SessionNotice::warning(msg, 5000), cx);
            return;
        };

        self.record_recent_workspace_folder(&clean_dir, cx);
        Self::probe_repo_workspace_async(clean_dir.clone(), window, cx);

        let base = base_target.unwrap_or_else(|| self.state.default_local_target());
        let target = workspace_persistence::apply_cwd_to_local_target(&base, &clean_dir, true);
        self.launch_local_target(&target, split, window, cx);
    }

    /// Opens a saved or picked local workspace folder in a new tab (or horizontal split pane),
    /// refreshing its recency timestamp and showing a warning toast if the folder no longer exists.
    pub fn open_workspace_folder(
        &mut self,
        path: &Path,
        split: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_local_target_in_folder(
            None,
            path,
            split.then_some(SplitDirection::Horizontal),
            window,
            cx,
        );
    }

    /// Creates a new local terminal tab or split pane honoring Preferences'
    /// [`NewSessionWorkingDirMode`] policy (`ProfileDefault`, `ReuseCurrent`, `Custom`, or
    /// `AskEveryTime`).
    pub fn open_local_session_with_policy(
        &mut self,
        base_target: Option<SessionTarget>,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }

        let base = base_target.unwrap_or_else(|| self.state.default_local_target());
        match self.state.config.terminal.new_session_working_dir_mode {
            NewSessionWorkingDirMode::ProfileDefault => {
                self.launch_local_target(&base, split, window, cx);
            }
            NewSessionWorkingDirMode::ReuseCurrent => {
                let target = if let Some(cwd) = self.active_local_working_dir(cx) {
                    workspace_persistence::apply_cwd_to_local_target(&base, &cwd, true)
                } else {
                    base
                };
                self.launch_local_target(&target, split, window, cx);
            }
            NewSessionWorkingDirMode::Custom => {
                let target = if let Some(custom_dir) =
                    self.state.config.terminal.resolve_custom_working_dir()
                {
                    if let Some(clean_dir) =
                        workspace_persistence::resolve_existing_cwd_dir(&custom_dir)
                    {
                        workspace_persistence::apply_cwd_to_local_target(&base, &clean_dir, true)
                    } else {
                        let i18n = self.i18n_snapshot();
                        let display = custom_dir.to_string_lossy();
                        let msg = i18n.fmt(WorkbenchKey::working_folder_custom_missing(
                            display.as_ref(),
                        ));
                        let notice_sid = self
                            .state
                            .active_pane_and_session()
                            .map_or_else(SessionId::new, |(_, sid)| sid);
                        self.show_session_notice(notice_sid, SessionNotice::warning(msg, 5000), cx);
                        base
                    }
                } else {
                    base
                };
                self.launch_local_target(&target, split, window, cx);
            }
            NewSessionWorkingDirMode::AskEveryTime => {
                self.open_workspace_folder_picker_for_target(Some(base), split, window, cx);
            }
        }
    }

    /// Launches a local profile selected inside the `+ ▾` popover while applying the popover's
    /// active [`state::PopoverWorkingDirSelection`] override (`Default`, `CurrentTab`, or `Custom`).
    pub fn launch_local_profile_from_popover(
        &mut self,
        profile_index: usize,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.state.local_profiles.profiles.get(profile_index) else {
            return;
        };
        let target = profile.to_session_target();
        let selection = std::mem::take(&mut self.state.popover_working_dir);
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }

        match selection {
            state::PopoverWorkingDirSelection::Default => {
                self.open_local_session_with_policy(Some(target), split, window, cx);
            }
            state::PopoverWorkingDirSelection::CurrentTab => {
                let effective = if let Some(cwd) = self.active_local_working_dir(cx) {
                    workspace_persistence::apply_cwd_to_local_target(&target, &cwd, true)
                } else {
                    target
                };
                self.launch_local_target(&effective, split, window, cx);
            }
            state::PopoverWorkingDirSelection::Custom(dir) => {
                self.open_local_target_in_folder(Some(target), &dir, split, window, cx);
            }
        }
    }

    /// Opens a new local terminal tab in the active local tab's current working folder (falling
    /// back to the default profile directory when the active session has no local CWD).
    pub fn open_local_tab_in_current_folder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let base = self.state.default_local_target();
        let target = if let Some(cwd) = self.active_local_working_dir(cx) {
            workspace_persistence::apply_cwd_to_local_target(&base, &cwd, true)
        } else {
            base
        };
        self.open_new_tab(&target, window, cx);
    }

    /// Launches the native OS directory picker for an optional specific local `base_target` and
    /// tab/split destination.
    pub fn open_workspace_folder_picker_for_target(
        &mut self,
        base_target: Option<SessionTarget>,
        split: Option<SplitDirection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .state
            .active_popover
            .as_ref()
            .is_some_and(|p| p.as_str() == titlebar::CORE_POPOVER_LOCAL_PROFILES)
        {
            self.set_active_popover(None, cx);
        }
        let i18n = self.i18n_snapshot();
        let prompt = match base_target.as_ref() {
            Some(target) if !target.label.trim().is_empty() => i18n.fmt_shared(
                WorkbenchKey::working_folder_picker_for_profile(target.label.trim()),
            ),
            _ if split.is_some() => i18n.msg_shared(WorkbenchKey::WorkingFolderOpenSplitPicker),
            _ => i18n.msg_shared(WorkbenchKey::WorkspaceFoldersOpenPicker),
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().find(|p| p.is_dir())
            {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.open_local_target_in_folder(base_target, &dir, split, window, cx);
                        window.activate_window();
                    });
                });
            }
        })
        .detach();
    }

    /// Launches the native OS folder picker to populate the `+ ▾` popover's target working folder,
    /// keeping the popover open so the user can launch any listed profile in that folder.
    pub fn open_popover_working_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .i18n_snapshot()
            .msg_shared(WorkbenchKey::TooltipChooseWorkingFolder);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().find(|p| p.is_dir())
            {
                let clean = workspace_persistence::resolve_existing_cwd_dir(&dir).unwrap_or(dir);
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.set_active_popover(
                            Some(OverlayId::new(titlebar::CORE_POPOVER_LOCAL_PROFILES)),
                            cx,
                        );
                        wb.state.popover_working_dir =
                            state::PopoverWorkingDirSelection::Custom(clean);
                        window.activate_window();
                        cx.notify();
                    });
                });
            }
        })
        .detach();
    }

    /// Launches the native OS folder picker for Preferences -> Terminal custom working folder.
    pub fn open_default_working_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .i18n_snapshot()
            .msg_shared(AppSettingsKey::WorkingDirPickerPrompt);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.apply_default_working_dir_setting(Some(dir), cx);
                        window.activate_window();
                    });
                });
            }
        })
        .detach();
    }

    /// Validates and persists the Preferences -> Terminal custom default working folder.
    pub fn apply_default_working_dir_setting(
        &mut self,
        next_dir: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let i18n = self.i18n_snapshot();
        match next_dir.and_then(|p| TerminalSettings::normalize_working_dir(&p.to_string_lossy())) {
            None => {
                let changed = self.state.config.terminal.default_working_dir.is_some();
                self.state.config.terminal.default_working_dir = None;
                self.state.terminal_ui.working_dir_focused = false;
                self.state.terminal_ui.working_dir_dirty = false;
                self.state.terminal_ui.working_dir_error = None;
                self.state
                    .terminal_ui
                    .sync_inputs_from_terminal(&self.state.config.terminal);
                self.state.terminal_ui.working_dir_status =
                    Some(i18n.msg(AppSettingsKey::WorkingDirCleared).into_owned());
                if changed {
                    self.schedule_debounced_save(cx);
                }
            }
            Some(raw_path) => {
                let expanded = TerminalSettings::expand_working_dir_with_home(
                    &raw_path,
                    dirs::home_dir().as_deref(),
                );
                if workspace_persistence::resolve_existing_cwd_dir(&expanded).is_some() {
                    // Preserve `~` shorthand when entered manually; otherwise normalize separators / verbatim prefixes.
                    let stored = if raw_path.to_string_lossy().starts_with('~') {
                        raw_path
                    } else {
                        normalize_workspace_folder_path(&raw_path.to_string_lossy())
                            .map_or(raw_path, PathBuf::from)
                    };
                    let changed =
                        self.state.config.terminal.default_working_dir.as_ref() != Some(&stored);
                    self.state.config.terminal.default_working_dir = Some(stored);
                    self.state.terminal_ui.working_dir_focused = false;
                    self.state.terminal_ui.working_dir_dirty = false;
                    self.state.terminal_ui.working_dir_error = None;
                    self.state
                        .terminal_ui
                        .sync_inputs_from_terminal(&self.state.config.terminal);
                    self.state.terminal_ui.working_dir_status =
                        Some(i18n.msg(AppSettingsKey::WorkingDirSaved).into_owned());
                    if changed {
                        self.schedule_debounced_save(cx);
                    }
                } else {
                    let display = raw_path.to_string_lossy().into_owned();
                    self.state.terminal_ui.working_dir_input = TextEditState::new(display.clone());
                    self.state.terminal_ui.working_dir_dirty = true;
                    self.state.terminal_ui.working_dir_status = None;
                    self.state.terminal_ui.working_dir_error =
                        Some(i18n.fmt(AppSettingsKey::working_dir_invalid(display.as_str())));
                }
            }
        }
        cx.notify();
    }

    pub(super) fn format_log_dir_fallback_warning(&mut self) -> Option<String> {
        let (failed_dir, err_msg) = self.services.log_runtime.fallback_warning()?;
        let i18n = self.i18n_snapshot();
        let path_display = failed_dir.display().to_string();
        Some(i18n.fmt(AppSettingsKey::logging_dir_fallback_warning(
            path_display.as_str(),
            err_msg.as_str(),
        )))
    }

    /// Launches the native OS folder picker so users can choose a custom log directory.
    pub fn open_log_dir_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let prompt = self
            .i18n_snapshot()
            .msg_shared(AppSettingsKey::LoggingDirPickerPrompt);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = win_handle.update(cx, |_, window, cx| {
                    let _ = this.update(cx, |wb, cx| {
                        wb.apply_log_dir_setting(Some(dir), cx);
                        window.activate_window();
                    });
                });
            }
        })
        .detach();
    }

    /// Validates, live-switches, and persists the custom application log directory.
    pub fn apply_log_dir_setting(&mut self, next_dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let mut candidate = self.state.config.logging.clone();
        candidate.log_dir = next_dir;
        let candidate = candidate.clamped();

        let i18n = self.i18n_snapshot();
        match self
            .services
            .log_runtime
            .set_log_dir(&candidate, self.state.config_store.root_dir())
        {
            Ok(_) => {
                let changed = self.state.config.logging.log_dir != candidate.log_dir;
                self.state
                    .config
                    .logging
                    .log_dir
                    .clone_from(&candidate.log_dir);
                self.state.terminal_ui.log_dir_focused = false;
                self.state.terminal_ui.log_dir_dirty = false;
                self.state.terminal_ui.log_dir_error = None;
                self.state
                    .terminal_ui
                    .sync_inputs_from_logging(&self.state.config.logging);
                self.state.terminal_ui.log_dir_status = Some(
                    i18n.msg(if self.state.config.logging.is_custom_log_dir() {
                        AppSettingsKey::LoggingDirSwitchedLive
                    } else {
                        AppSettingsKey::LoggingDirResetLive
                    })
                    .into_owned(),
                );
                if changed {
                    self.schedule_debounced_save(cx);
                }
            }
            Err(err) => {
                tracing::warn!(%err, "failed to switch application log directory");
                if let Some(ref attempted) = candidate.log_dir {
                    self.state.terminal_ui.log_dir_input =
                        TextEditState::new(attempted.to_string_lossy().into_owned());
                }
                self.state.terminal_ui.log_dir_dirty = true;
                self.state.terminal_ui.log_dir_status = None;
                let err_msg = err.to_string();
                self.state.terminal_ui.log_dir_error =
                    Some(i18n.fmt(AppSettingsKey::logging_dir_invalid(err_msg.as_str())));
            }
        }
        cx.notify();
    }

    pub(super) fn publish_and_save_recent_workspaces(&mut self, cx: &mut Context<Self>) {
        self.services
            .workspace_hub
            .set_recent_workspaces(self.state.recent_workspaces.clone());
        if cx.has_global::<AppSharedContext>() {
            let mut next_rev = self.services.last_seen_recent_workspaces_rev;
            cx.update_global::<AppSharedContext, _>(|shared, _cx| {
                shared.bump_recent_workspaces_revision();
                next_rev = shared.recent_workspaces_revision;
            });
            self.services.last_seen_recent_workspaces_rev = next_rev;
        }
        self.schedule_recent_workspaces_save(cx);
    }

    pub(super) fn schedule_recent_workspaces_save(&mut self, cx: &mut Context<Self>) {
        self.services.recent_workspaces_dirty = true;
        let store = self.state.config_store.clone();
        let snapshot = self.state.recent_workspaces.clone();
        self.services.recent_workspaces_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let saved = cx
                .background_executor()
                .spawn(async move { store.save_recent_workspaces(&snapshot) })
                .await;
            match saved {
                Ok(()) => {
                    let _ = this.update(cx, |wb, _| {
                        wb.services.recent_workspaces_dirty = false;
                    });
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to save Pawsh recent_workspaces.json");
                }
            }
        }));
    }

    /// Tracks normal window dimensions & maximized state on live bounds changes, persisting
    /// memorized startup dimensions with a 600ms debounce when `RememberLast` mode is active.
    pub(crate) fn on_window_bounds_observed(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.chrome.force_closing || self.chrome.quake_controller.visor_active {
            return;
        }
        let Some((w, h, maximized)) =
            capture_normal_window_size(window, self.layout.last_normal_window_size)
        else {
            return;
        };
        self.layout.last_normal_window_size = (w, h);
        if self.state.config.window.startup_size_mode
            != pawsh_config::WindowStartupSizeMode::RememberLast
        {
            return;
        }
        if !self
            .state
            .config
            .window
            .record_remembered_size(w, h, maximized)
        {
            return;
        }
        self.layout.window_size_dirty = true;
        self.schedule_remembered_window_size_save(cx);
        if self.state.settings_open
            && self.state.active_settings_tab == crate::core_settings::TAB_WORKSPACE
        {
            cx.notify();
        }
    }

    pub(super) fn schedule_remembered_window_size_save(&mut self, cx: &mut Context<Self>) {
        let store = self.state.config_store.clone();
        let config = self.state.config.clone();
        self.services.window_size_save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(600))
                .await;
            let save_res = cx
                .background_executor()
                .spawn(async move { store.save_config(&config) })
                .await;
            match save_res {
                Ok(()) => {
                    let _ = this.update(cx, |wb, _| {
                        wb.layout.window_size_dirty = false;
                    });
                }
                Err(err) => {
                    tracing::warn!(%err, "failed to persist memorized window size to config.toml");
                }
            }
        }));
    }

    /// Synchronously captures and flushes any memorized starting window size to `config.toml`
    /// before the window closes or drops.
    pub fn flush_remembered_window_size_sync(&mut self, window: Option<&Window>) {
        if self.state.config.window.startup_size_mode
            == pawsh_config::WindowStartupSizeMode::RememberLast
            && !self.chrome.quake_controller.visor_active
            && let Some(win) = window
            && let Some((w, h, maximized)) =
                capture_normal_window_size(win, self.layout.last_normal_window_size)
        {
            self.layout.last_normal_window_size = (w, h);
            if self
                .state
                .config
                .window
                .record_remembered_size(w, h, maximized)
            {
                self.layout.window_size_dirty = true;
            }
        }

        if !self.layout.window_size_dirty {
            return;
        }
        self.services.window_size_save_task = None;
        if let Err(err) = self.state.config_store.save_config(&self.state.config) {
            tracing::warn!(%err, "failed to flush memorized window size before close");
        } else {
            self.layout.window_size_dirty = false;
        }
    }

    /// Applies the configured starting window size immediately to the live window.
    pub(crate) fn apply_startup_size_to_window(&mut self, window: &mut Window) {
        if self.chrome.quake_controller.visor_active {
            return;
        }
        let (w, h, want_maximized) = self.state.config.window.resolved_startup_size();
        let target = size(px(f32::from(w)), px(f32::from(h)));
        if want_maximized {
            if !window.is_maximized() {
                pawsh_ui::window_chrome::toggle_window_maximize(window);
            }
        } else {
            if window.is_maximized() {
                pawsh_ui::window_chrome::toggle_window_maximize(window);
            }
            window.resize(target);
            self.layout.last_normal_window_size = (w, h);
        }
    }

    /// Synchronously flushes any pending recent/pinned workspace folders to disk before exit.
    pub fn flush_recent_workspaces_sync(&mut self) {
        if !self.services.recent_workspaces_dirty {
            return;
        }
        self.services.recent_workspaces_save_task = None;
        if let Err(err) = self
            .state
            .config_store
            .save_recent_workspaces(&self.state.recent_workspaces)
        {
            tracing::warn!(%err, "failed to flush recent_workspaces.json before close");
        } else {
            self.services.recent_workspaces_dirty = false;
        }
    }

    pub(super) fn flush_workspace_state_sync_excluding(
        &mut self,
        excluded_window_id: WindowId,
        window: &Window,
    ) {
        self.flush_remembered_window_size_sync(Some(window));
        self.flush_recent_workspaces_sync();
        if !self.state.config.workspace.restore_workspace {
            return;
        }
        self.services
            .workspace_hub
            .remove_window_snapshot(excluded_window_id);
        let ws = self
            .services
            .workspace_hub
            .collect_workspace_state(self.state.window_id, unix_epoch_ms());
        if let Err(err) = self.state.config_store.save_workspace_state(&ws) {
            tracing::warn!(%err, "failed to flush workspace.json after removing closed window");
        }
    }

    pub(super) fn collect_sessions_for_close_confirm(
        &self,
        intent: CloseConfirmIntent,
        self_window: AnyWindowHandle,
        cx: &gpui_kit::App,
    ) -> Vec<close_confirm::CloseConfirmSessionItem> {
        match intent {
            CloseConfirmIntent::CloseWindow => self.state.active_sessions_for_close_confirm(),
            CloseConfirmIntent::QuitApp => {
                let mut out = self.state.active_sessions_for_close_confirm();
                for (_, wb_entity) in other_workbench_windows(self_window, cx) {
                    let wb = wb_entity.read(cx);
                    out.extend(wb.state.active_sessions_for_close_confirm());
                }
                out
            }
        }
    }
}
