//! Inline input editing, UI toggles, sorting, selection, per-host bookmarks, and drag-out state.

use super::SftpSharedState;
use super::types::InputEditOp;
use super::types::RemoteDragPayload;
use super::types::SftpActiveInput;
use super::types::SftpConfig;
use super::types::SftpContextMenuState;
use super::types::SftpInstanceKey;
use super::types::SftpSessionPane;
use super::types::SortColumn;
use super::watchers::resolve_remote_cwd_path;
use crate::bookmarks::add_or_update_bookmark;
use crate::bookmarks::default_label_for_path;
use crate::bookmarks::normalize_host_key;
use crate::bookmarks::remove_bookmark;
use crate::bookmarks::rename_bookmark;
use crate::conflict::next_conflict_policy;
use crate::i18n::SftpKey;
use crate::local_fs::normalize_local_path;
use crate::local_fs::normalize_local_path_buf;
use crate::selection::{
    SelectionModifiers, SftpPaneFocus, apply_click_selection, apply_right_click_selection,
    apply_select_all, is_selectable_local_entry, is_selectable_remote_entry,
};
use crate::transfers::normalize_remote_path;
use crate::transfers::parse_octal_mode;
use crate::transfers::remote_parent_path;
use gpui_kit::App;
use gpui_kit::Keystroke;
use pawsh_ssh::SftpDirEntry;
use pawsh_ssh::join_remote_path;
use pawsh_ui::TextEditOutcome;
use pawsh_ui::TextEditState;
use std::collections::HashSet;
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl SftpSharedState {
    pub fn focused_input(&self) -> Option<(SftpInstanceKey, SftpActiveInput)> {
        let key = (*self.focused_instance.read())?;
        let guard = self.instances.read();
        let pane = guard.get(&key)?;
        if pane.snap.active_input.is_active() {
            Some((key, pane.snap.active_input.clone()))
        } else {
            None
        }
    }

    /// Returns the instance key currently displaying an open preview/quick-edit modal, if any.
    pub fn open_preview_instance(&self) -> Option<SftpInstanceKey> {
        self.instances
            .read()
            .iter()
            .find_map(|(&k, pane)| pane.snap.preview.is_some().then_some(k))
    }

    pub fn focus_input(&self, key: SftpInstanceKey, input: &SftpActiveInput, initial: String) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.close_context_menu();
        pane.snap.active_input = input.clone();
        pane.snap.input_edit = TextEditState::new(initial);
        pane.snap.input_buffer = pane.snap.input_edit.text().to_string();
        Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        if matches!(input, SftpActiveInput::None) {
            *self.focused_instance.write() = None;
            self.has_focused_input.store(false, Ordering::Release);
        } else {
            *self.focused_instance.write() = Some(key);
            self.has_focused_input.store(true, Ordering::Release);
        }
        self.bump_revision();
    }

    pub fn set_input_selection(&self, key: SftpInstanceKey, anchor: Option<usize>, cursor: usize) {
        let mut guard = self.instances.write();
        let Some(pane) = guard.get_mut(&key) else {
            return;
        };
        if !pane.snap.active_input.is_active() {
            return;
        }
        pane.snap.input_edit.set_selection(anchor, cursor);
        *self.focused_instance.write() = Some(key);
        self.has_focused_input.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn set_input_text(&self, key: SftpInstanceKey, text: String) {
        let mut guard = self.instances.write();
        let Some(pane) = guard.get_mut(&key) else {
            return;
        };
        if !pane.snap.active_input.is_active() {
            return;
        }
        pane.snap.input_edit.set_text(text);
        pane.sync_input_buffer();
        *self.focused_instance.write() = Some(key);
        self.has_focused_input.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn handle_focused_keystroke(&self, keystroke: &Keystroke, cx: &mut App) -> TextEditOutcome {
        let Some(key) = *self.focused_instance.read() else {
            return TextEditOutcome::Ignored;
        };
        let mut guard = self.instances.write();
        let Some(pane) = guard.get_mut(&key) else {
            return TextEditOutcome::Ignored;
        };
        if !pane.snap.active_input.is_active() {
            return TextEditOutcome::Ignored;
        }
        let outcome = pane.snap.input_edit.handle_keystroke(keystroke, cx, false);
        match outcome {
            TextEditOutcome::TextChanged => {
                pane.sync_input_buffer();
                drop(guard);
                self.bump_revision();
            }
            TextEditOutcome::SelectionChanged => {
                drop(guard);
                self.bump_revision();
            }
            TextEditOutcome::Ignored => {}
        }
        outcome
    }

    pub fn copy_focused_selection(&self) -> Option<String> {
        let key = (*self.focused_instance.read())?;
        let guard = self.instances.read();
        let pane = guard.get(&key)?;
        if !pane.snap.active_input.is_active() {
            return None;
        }
        Some(pane.snap.input_edit.copy_text(false).unwrap_or_default())
    }

    pub fn cancel_input(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            if matches!(pane.snap.active_input, SftpActiveInput::QuickConnect) {
                pane.snap.quick_connect_draft = pane.snap.input_edit.text().to_string();
            }
            pane.snap.active_input = SftpActiveInput::None;
            pane.snap.input_edit.clear();
            pane.snap.input_buffer.clear();
        }
        if *self.focused_instance.read() == Some(key) {
            *self.focused_instance.write() = None;
            self.has_focused_input.store(false, Ordering::Release);
        }
        self.bump_revision();
    }

    /// Handles text insertion / backspace inside the currently focused SFTP input field.
    pub fn edit_focused_input(&self, op: InputEditOp) -> Option<SftpInstanceKey> {
        let key = (*self.focused_instance.read())?;
        let mut guard = self.instances.write();
        let pane = guard.get_mut(&key)?;
        if !pane.snap.active_input.is_active() {
            return None;
        }
        match op {
            InputEditOp::Insert(text) => {
                pane.snap.input_edit.insert_single_line(&text);
            }
            InputEditOp::Backspace => {
                pane.snap.input_edit.backspace();
            }
            InputEditOp::Clear => {
                pane.snap.input_edit.clear();
            }
        }
        pane.sync_input_buffer();
        self.bump_revision();
        Some(key)
    }

    /// Commits the focused inline input. Returns `Some(updated_config)` if plugin config changed
    /// and should be persisted via `HostAction::SavePluginConfig`.
    pub fn submit_input(self: &Arc<Self>, key: SftpInstanceKey) -> Option<SftpConfig> {
        let (mode, text, remote_dir, local_base_dir) = {
            let mut guard = self.instances.write();
            let pane = guard.get_mut(&key)?;
            let mode = std::mem::take(&mut pane.snap.active_input);
            let text = pane.snap.input_edit.text().to_string();
            pane.snap.input_edit.clear();
            pane.snap.input_buffer.clear();
            if matches!(mode, SftpActiveInput::QuickConnect) {
                pane.snap.quick_connect_draft.clone_from(&text);
            }
            let local_base = (!pane.snap.local_showing_drives).then(|| pane.snap.local_dir.clone());
            (mode, text, pane.snap.remote_dir.clone(), local_base)
        };
        if *self.focused_instance.read() == Some(key) {
            *self.focused_instance.write() = None;
            self.has_focused_input.store(false, Ordering::Release);
        }

        let trimmed = text.trim();
        let mut config_to_save = None;

        match mode {
            SftpActiveInput::None => {}
            SftpActiveInput::SearchFilter => {
                if let Some(pane) = self.instances.write().get_mut(&key) {
                    pane.snap.search_query = trimmed.to_string();
                }
            }
            SftpActiveInput::QuickConnect => {
                if !trimmed.is_empty() {
                    self.connect_quick_target(key, trimmed);
                }
            }
            SftpActiveInput::LocalPath => {
                if trimmed == ".." {
                    self.navigate_local_up(key);
                } else if let Some(resolved) =
                    normalize_local_path(trimmed, local_base_dir.as_deref())
                {
                    self.navigate_local(key, resolved);
                }
            }
            SftpActiveInput::RemotePath => {
                if !trimmed.is_empty() {
                    let norm = normalize_remote_path(trimmed);
                    self.spawn_navigate_remote(key, &norm);
                }
            }
            SftpActiveInput::NewFolder => {
                if !trimmed.is_empty() && !trimmed.contains('/') {
                    let target = join_remote_path(&remote_dir, trimmed);
                    self.spawn_mkdir(key, target, trimmed.to_string());
                } else if !trimmed.is_empty() {
                    self.set_banner(key, true, "Folder name cannot contain '/'".to_string());
                }
            }
            SftpActiveInput::Rename { original_path, .. } => {
                if !trimmed.is_empty() && !trimmed.contains('/') {
                    let parent = remote_parent_path(&original_path);
                    let new_path = join_remote_path(&parent, trimmed);
                    self.spawn_rename(key, original_path, new_path, trimmed.to_string());
                } else if !trimmed.is_empty() {
                    self.set_banner(key, true, "New name cannot contain '/'".to_string());
                }
            }
            SftpActiveInput::Chmod { target_path, .. } => {
                if let Some(mode_val) = parse_octal_mode(trimmed) {
                    self.spawn_chmod(key, target_path, mode_val);
                } else {
                    self.set_banner(
                        key,
                        true,
                        format!("Invalid octal mode '{trimmed}' (example: 0755)"),
                    );
                }
            }
            SftpActiveInput::UploadLocalPath => {
                if let Some(path) = normalize_local_path(trimmed, local_base_dir.as_deref()) {
                    self.spawn_upload(key, path);
                }
            }
            SftpActiveInput::ExternalEditor => {
                let next_editor = (!trimmed.is_empty()).then(|| trimmed.to_string());
                let updated = self.set_external_editor(next_editor);
                self.set_banner(
                    key,
                    false,
                    pawsh_core::global_i18n()
                        .msg(SftpKey::NoticeEditorUpdated)
                        .into_owned(),
                );
                config_to_save = Some(updated);
            }
            SftpActiveInput::RemoteSearchFilename => {
                if let Some(pane) = self.instances.write().get_mut(&key) {
                    pane.snap.remote_search.open = true;
                    pane.snap.remote_search.filename_query = trimmed.to_string();
                }
                self.spawn_remote_search(key);
            }
            SftpActiveInput::RemoteSearchContent => {
                if let Some(pane) = self.instances.write().get_mut(&key) {
                    pane.snap.remote_search.open = true;
                    pane.snap.remote_search.content_query = trimmed.to_string();
                }
                self.spawn_remote_search(key);
            }
            SftpActiveInput::AddBookmark { path } => {
                config_to_save = self.add_bookmark(key, trimmed, &path);
            }
            SftpActiveInput::RenameBookmark { bookmark_id, .. } => {
                if !trimmed.is_empty() {
                    config_to_save = self.rename_bookmark(key, &bookmark_id, trimmed);
                }
            }
            SftpActiveInput::StageLocalFolder { entry } => {
                if let Some(target_dir) = normalize_local_path(trimmed, local_base_dir.as_deref()) {
                    self.spawn_download_to_dir(key, entry, target_dir);
                }
            }
        }
        self.bump_revision();
        config_to_save
    }

    pub fn set_banner(&self, key: SftpInstanceKey, is_error: bool, msg: String) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.status_banner = Some((is_error, msg));
        }
        self.bump_revision();
    }

    pub fn clear_banner(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.status_banner = None;
        }
        self.bump_revision();
    }

    pub fn toggle_follow_active_ssh(&self, key: SftpInstanceKey) -> SftpConfig {
        let next_follow = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.follow_active_ssh = !pane.snap.follow_active_ssh;
            if pane.snap.follow_active_ssh {
                // Re-enabling Follow Active SSH clears any prior manual disconnect suppression
                // so the next render immediately attaches to the focused SSH session.
                pane.auto_attach_suppressed_for = None;
            }
            pane.snap.follow_active_ssh
        };
        let mut cfg = self.config.write();
        cfg.follow_active_ssh = next_follow;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    /// Toggles "Follow Terminal CWD" for `key`, persists it in `SftpConfig`, and when enabled
    /// immediately navigates to the bound session's tracked CWD (or wakes live shell CWD probing).
    pub fn toggle_follow_terminal_cwd(self: &Arc<Self>, key: SftpInstanceKey) -> SftpConfig {
        let (next_follow, immediate_nav) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.follow_terminal_cwd = !pane.snap.follow_terminal_cwd;
            let enabled = pane.snap.follow_terminal_cwd;
            let nav = if enabled && pane.snap.connection.is_connected() {
                pane.exec_cwd_reset.fetch_add(1, Ordering::AcqRel);
                pane.sync_wake.notify_one();
                pane.snap.bound_session_id.and_then(|sid| {
                    let tracked = self.session_cwds.read().get(&sid).cloned()?;
                    let resolved = resolve_remote_cwd_path(&tracked, Some(&pane.snap.remote_home))?;
                    if resolved == pane.snap.remote_dir {
                        pane.last_followed_cwd = Some((sid, resolved));
                        None
                    } else {
                        pane.last_followed_cwd = Some((sid, resolved.clone()));
                        Some((sid, resolved))
                    }
                })
            } else {
                None
            };
            (enabled, nav)
        };
        let out = {
            let mut cfg = self.config.write();
            cfg.follow_terminal_cwd = next_follow;
            cfg.clone()
        };
        if let Some((sid, target_dir)) = immediate_nav {
            self.spawn_follow_cwd_remote(key, sid, &target_dir);
        }
        self.bump_revision();
        out
    }

    /// Cycles the default transfer conflict policy (`Ask` -> `Overwrite` -> `OverwriteIfNewer` -> `Rename` -> `Skip`).
    pub fn cycle_conflict_policy(&self, key: SftpInstanceKey) -> SftpConfig {
        let out = {
            let mut cfg = self.config.write();
            cfg.conflict_policy = next_conflict_policy(cfg.conflict_policy);
            cfg.clone()
        };
        self.conflicts.clear_batch_override(key);
        for pane in self.instances.write().values_mut() {
            pane.snap.conflict_policy = out.conflict_policy;
        }
        self.bump_revision();
        out
    }

    pub fn set_external_editor(&self, editor: Option<String>) -> SftpConfig {
        let out = {
            let mut cfg = self.config.write();
            cfg.external_editor = editor;
            cfg.clone()
        };
        for pane in self.instances.write().values_mut() {
            pane.snap.external_editor.clone_from(&out.external_editor);
        }
        self.bump_revision();
        out
    }

    pub fn toggle_show_hidden(&self, key: SftpInstanceKey) -> SftpConfig {
        let next_hidden = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.show_hidden = !pane.snap.show_hidden;
            pane.snap.show_hidden
        };
        let mut cfg = self.config.write();
        cfg.show_hidden = next_hidden;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    pub fn set_sort(&self, key: SftpInstanceKey, column: SortColumn) -> SftpConfig {
        let (col, asc) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            if pane.snap.sort_column == column {
                pane.snap.sort_ascending = !pane.snap.sort_ascending;
            } else {
                pane.snap.sort_column = column;
                pane.snap.sort_ascending = true;
            }
            (pane.snap.sort_column, pane.snap.sort_ascending)
        };
        let mut cfg = self.config.write();
        cfg.sort_column = col;
        cfg.sort_ascending = asc;
        let out = cfg.clone();
        drop(cfg);
        self.bump_revision();
        out
    }

    /// Returns the instance key currently displaying an open delete confirmation modal, if any.
    pub fn open_delete_confirm_instance(&self) -> Option<SftpInstanceKey> {
        self.find_open_delete_confirm_instance(|_| true)
    }

    /// Returns an instance key displaying an open delete confirmation modal that satisfies `pred`.
    pub fn find_open_delete_confirm_instance(
        &self,
        mut pred: impl FnMut(SftpInstanceKey) -> bool,
    ) -> Option<SftpInstanceKey> {
        self.instances
            .read()
            .iter()
            .find_map(|(&k, pane)| (!pane.snap.pending_delete.is_empty() && pred(k)).then_some(k))
    }

    /// Cancels any open delete confirmation modals owned by bound SFTP workspace tabs.
    pub fn cancel_bound_tab_pending_deletes(&self) {
        let mut changed = false;
        {
            let mut guard = self.instances.write();
            for (&k, pane) in &mut *guard {
                if matches!(k, SftpInstanceKey::BoundTab(_)) && !pane.snap.pending_delete.is_empty()
                {
                    pane.clear_pending_delete();
                    changed = true;
                }
            }
            if changed {
                Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            }
        }
        if changed {
            self.bump_revision();
        }
    }

    /// Returns the instance key currently displaying an open right-click context menu, if any.
    pub fn open_context_menu_instance(&self) -> Option<SftpInstanceKey> {
        self.find_open_context_menu_instance(|_| true)
    }

    /// Returns an instance key displaying an open right-click context menu that satisfies `pred`.
    pub fn find_open_context_menu_instance(
        &self,
        mut pred: impl FnMut(SftpInstanceKey) -> bool,
    ) -> Option<SftpInstanceKey> {
        self.instances
            .read()
            .iter()
            .find_map(|(&k, pane)| (pane.snap.context_menu.is_some() && pred(k)).then_some(k))
    }

    /// Closes open right-click context menus on non-standalone workbench instances.
    pub fn close_non_standalone_context_menus(&self) {
        let mut changed = false;
        {
            let mut guard = self.instances.write();
            for (&k, pane) in &mut *guard {
                if !matches!(k, SftpInstanceKey::Standalone) && pane.snap.context_menu.is_some() {
                    pane.close_context_menu();
                    changed = true;
                }
            }
            if changed {
                Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            }
        }
        if changed {
            self.bump_revision();
        }
    }

    /// Returns the instance key whose file list currently holds keyboard focus, if any.
    pub fn focused_browser_instance(&self) -> Option<SftpInstanceKey> {
        *self.focused_browser.read()
    }

    /// Focuses the file list of `key` (setting its active pane to `pane`).
    pub fn focus_browser_pane(&self, key: SftpInstanceKey, pane_focus: SftpPaneFocus) {
        let pane_changed = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            let changed = pane.snap.active_pane != pane_focus;
            pane.snap.active_pane = pane_focus;
            changed
        };
        let focus_changed = {
            let mut fb = self.focused_browser.write();
            let changed = *fb != Some(key);
            *fb = Some(key);
            self.has_focused_browser.store(true, Ordering::Release);
            changed
        };
        if pane_changed || focus_changed {
            self.bump_revision();
        }
    }

    /// Releases keyboard focus for `key` (if it currently owns browser focus).
    pub fn clear_browser_focus(&self, key: SftpInstanceKey) {
        if !self.has_focused_browser.load(Ordering::Acquire) {
            return;
        }
        let mut fb = self.focused_browser.write();
        if *fb == Some(key) {
            *fb = None;
            self.has_focused_browser.store(false, Ordering::Release);
        }
    }

    /// Releases keyboard focus regardless of which SFTP instance held it.
    pub fn clear_all_browser_focus(&self) {
        *self.focused_browser.write() = None;
        self.has_focused_browser.store(false, Ordering::Release);
    }

    pub fn select_remote(&self, key: SftpInstanceKey, path: String) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            let valid = pane
                .snap
                .remote_entries
                .iter()
                .find(|e| e.path == path)
                .map_or_else(
                    || is_selectable_remote_entry(&path, &path),
                    |e| is_selectable_remote_entry(&e.name, &e.path),
                );
            pane.close_context_menu();
            pane.clear_pending_delete();
            pane.snap.active_pane = SftpPaneFocus::Remote;
            if valid {
                pane.snap.selected_remotes.clear();
                pane.snap.selected_remotes.insert(path.clone());
                pane.snap.selected_remote = Some(path.clone());
                pane.snap.remote_selection_anchor = Some(path);
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    /// Applies Windows File Explorer click semantics (`Click`, `Ctrl/Cmd+Click`, `Shift+Click`,
    /// `Ctrl+Shift+Click`) to a remote row.
    pub fn click_remote_row(&self, key: SftpInstanceKey, path: &str, mods: SelectionModifiers) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.clear_pending_delete();
            pane.snap.active_pane = SftpPaneFocus::Remote;
            // Sync legacy direct `selected_remote` mutation if present.
            if pane.snap.selected_remotes.is_empty()
                && let Some(prev) = pane.snap.selected_remote.clone()
            {
                pane.snap.selected_remotes.insert(prev);
            }
            let ordered = pane.snap.visible_selectable_remote_paths();
            let target = path.to_string();
            apply_click_selection(
                &ordered,
                &target,
                mods,
                &mut pane.snap.selected_remotes,
                &mut pane.snap.selected_remote,
                &mut pane.snap.remote_selection_anchor,
            );
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    /// Replaces the remote selection directly (used by marquee rubber-band selection).
    pub fn set_remote_selection(
        &self,
        key: SftpInstanceKey,
        paths: Vec<String>,
        primary: Option<String>,
        anchor: Option<String>,
    ) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.snap.active_pane = SftpPaneFocus::Remote;
            let valid: HashSet<String> = pane
                .snap
                .remote_entries
                .iter()
                .filter(|e| is_selectable_remote_entry(&e.name, &e.path))
                .map(|e| e.path.clone())
                .collect();
            pane.snap.selected_remotes = paths.into_iter().filter(|p| valid.contains(p)).collect();
            pane.snap.selected_remote = primary
                .filter(|p| pane.snap.selected_remotes.contains(p))
                .or_else(|| {
                    pane.snap
                        .visible_selectable_remote_paths()
                        .into_iter()
                        .find(|p| pane.snap.selected_remotes.contains(p))
                });
            pane.snap.remote_selection_anchor = anchor
                .filter(|a| valid.contains(a))
                .or_else(|| pane.snap.selected_remote.clone());
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn select_all_remote(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.snap.active_pane = SftpPaneFocus::Remote;
            let ordered = pane.snap.visible_selectable_remote_paths();
            apply_select_all(
                &ordered,
                &mut pane.snap.selected_remotes,
                &mut pane.snap.selected_remote,
                &mut pane.snap.remote_selection_anchor,
            );
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn clear_remote_selection(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.clear_remote_selection();
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        self.bump_revision();
    }

    pub fn select_local(&self, key: SftpInstanceKey, path: PathBuf) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            let valid = !pane.snap.local_showing_drives
                && pane
                    .snap
                    .local_entries
                    .iter()
                    .find(|e| e.path == path)
                    .map_or_else(
                        || {
                            let name = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or_default();
                            !name.is_empty() && is_selectable_local_entry(name, &path)
                        },
                        |e| is_selectable_local_entry(&e.name, &e.path),
                    );
            pane.close_context_menu();
            pane.snap.active_pane = SftpPaneFocus::Local;
            if valid {
                pane.snap.selected_locals.clear();
                pane.snap.selected_locals.insert(path.clone());
                pane.snap.selected_local = Some(path.clone());
                pane.snap.local_selection_anchor = Some(path);
            }
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    /// Applies Windows File Explorer click semantics (`Click`, `Ctrl/Cmd+Click`, `Shift+Click`,
    /// `Ctrl+Shift+Click`) to a local row.
    pub fn click_local_row(&self, key: SftpInstanceKey, path: &Path, mods: SelectionModifiers) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.snap.active_pane = SftpPaneFocus::Local;
            if pane.snap.selected_locals.is_empty()
                && let Some(prev) = pane.snap.selected_local.clone()
            {
                pane.snap.selected_locals.insert(prev);
            }
            let ordered = pane.snap.visible_selectable_local_paths();
            let target = path.to_path_buf();
            apply_click_selection(
                &ordered,
                &target,
                mods,
                &mut pane.snap.selected_locals,
                &mut pane.snap.selected_local,
                &mut pane.snap.local_selection_anchor,
            );
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    /// Replaces the local selection directly (used by marquee rubber-band selection).
    pub fn set_local_selection(
        &self,
        key: SftpInstanceKey,
        paths: Vec<PathBuf>,
        primary: Option<PathBuf>,
        anchor: Option<PathBuf>,
    ) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.snap.active_pane = SftpPaneFocus::Local;
            if pane.snap.local_showing_drives {
                pane.clear_local_selection();
            } else {
                let valid: HashSet<PathBuf> = pane
                    .snap
                    .local_entries
                    .iter()
                    .filter(|e| is_selectable_local_entry(&e.name, &e.path))
                    .map(|e| e.path.clone())
                    .collect();
                pane.snap.selected_locals =
                    paths.into_iter().filter(|p| valid.contains(p)).collect();
                pane.snap.selected_local = primary
                    .filter(|p| pane.snap.selected_locals.contains(p))
                    .or_else(|| {
                        pane.snap
                            .visible_selectable_local_paths()
                            .into_iter()
                            .find(|p| pane.snap.selected_locals.contains(p))
                    });
                pane.snap.local_selection_anchor = anchor
                    .filter(|a| valid.contains(a))
                    .or_else(|| pane.snap.selected_local.clone());
            }
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn select_all_local(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.snap.active_pane = SftpPaneFocus::Local;
            let ordered = pane.snap.visible_selectable_local_paths();
            apply_select_all(
                &ordered,
                &mut pane.snap.selected_locals,
                &mut pane.snap.selected_local,
                &mut pane.snap.local_selection_anchor,
            );
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn clear_local_selection(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.close_context_menu();
            pane.clear_local_selection();
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        self.bump_revision();
    }

    /// Opens the right-click context menu in the remote pane, preserving multi-selection when
    /// right-clicking an already-selected item or selecting the clicked item if unselected.
    pub fn open_remote_context_menu(
        &self,
        key: SftpInstanceKey,
        target_path: Option<String>,
        anchor_x: f32,
        anchor_y: f32,
    ) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.snap.active_pane = SftpPaneFocus::Remote;
            if pane.snap.selected_remotes.is_empty()
                && let Some(prev) = pane.snap.selected_remote.clone()
            {
                pane.snap.selected_remotes.insert(prev);
            }
            match target_path {
                Some(path) => {
                    let ordered = pane.snap.visible_selectable_remote_paths();
                    if !apply_right_click_selection(
                        &ordered,
                        &path,
                        &mut pane.snap.selected_remotes,
                        &mut pane.snap.selected_remote,
                        &mut pane.snap.remote_selection_anchor,
                    ) {
                        // Ignore right-clicking non-selectable rows such as `..`.
                        return;
                    }
                }
                None => {
                    pane.clear_remote_selection();
                }
            }
            pane.snap.context_menu = Some(SftpContextMenuState {
                pane: SftpPaneFocus::Remote,
                anchor_x,
                anchor_y,
            });
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    /// Opens the right-click context menu in the local pane, preserving multi-selection when
    /// right-clicking an already-selected item or selecting the clicked item if unselected.
    pub fn open_local_context_menu(
        &self,
        key: SftpInstanceKey,
        target_path: Option<PathBuf>,
        anchor_x: f32,
        anchor_y: f32,
    ) {
        let mut guard = self.instances.write();
        if let Some(pane) = guard.get_mut(&key) {
            pane.snap.active_pane = SftpPaneFocus::Local;
            if pane.snap.selected_locals.is_empty()
                && let Some(prev) = pane.snap.selected_local.clone()
            {
                pane.snap.selected_locals.insert(prev);
            }
            match target_path {
                Some(path) => {
                    let ordered = pane.snap.visible_selectable_local_paths();
                    if !apply_right_click_selection(
                        &ordered,
                        &path,
                        &mut pane.snap.selected_locals,
                        &mut pane.snap.selected_local,
                        &mut pane.snap.local_selection_anchor,
                    ) {
                        return;
                    }
                }
                None => {
                    pane.clear_local_selection();
                }
            }
            pane.snap.context_menu = Some(SftpContextMenuState {
                pane: SftpPaneFocus::Local,
                anchor_x,
                anchor_y,
            });
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        drop(guard);
        *self.focused_browser.write() = Some(key);
        self.has_focused_browser.store(true, Ordering::Release);
        self.bump_revision();
    }

    pub fn close_context_menu(&self, key: SftpInstanceKey) {
        let mut changed = false;
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key)
                && pane.snap.context_menu.is_some()
            {
                pane.close_context_menu();
                changed = true;
            }
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        if changed {
            self.bump_revision();
        }
    }

    pub fn request_delete(&self, key: SftpInstanceKey, entry: SftpDirEntry) {
        self.request_delete_entries(key, vec![entry]);
    }

    /// Requests confirmation to delete all currently selected remote entries (1 or many).
    pub fn request_delete_selected(&self, key: SftpInstanceKey) {
        let entries: Vec<SftpDirEntry> = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            if !pane.snap.connection.is_connected() {
                return;
            }
            pane.snap
                .selected_remote_entries()
                .into_iter()
                .cloned()
                .collect()
        };
        self.request_delete_entries(key, entries);
    }

    /// Stages one or more selectable remote entries for delete confirmation (deduplicating paths
    /// and strictly excluding `.`, `..`, and `/`).
    pub fn request_delete_entries(&self, key: SftpInstanceKey, entries: Vec<SftpDirEntry>) {
        let mut seen = HashSet::with_capacity(entries.len());
        let filtered: Vec<SftpDirEntry> = entries
            .into_iter()
            .filter(|e| is_selectable_remote_entry(&e.name, &e.path) && seen.insert(e.path.clone()))
            .collect();
        if filtered.is_empty() {
            return;
        }
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.close_context_menu();
                pane.snap.pending_delete = filtered;
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        self.bump_revision();
    }

    pub fn cancel_delete(&self, key: SftpInstanceKey) {
        {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.clear_pending_delete();
            }
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
        }
        self.bump_revision();
    }

    // -----------------------------------------------------------------------
    // Per-Host Bookmarks
    // -----------------------------------------------------------------------

    fn host_key_for_instance(&self, key: SftpInstanceKey) -> Option<String> {
        self.instances
            .read()
            .get(&key)
            .and_then(|pane| pane.snap.connection.label().map(normalize_host_key))
            .filter(|s| !s.is_empty())
    }

    /// Toggles pinning of the active remote directory on `key`.
    pub fn toggle_pin_current_dir(&self, key: SftpInstanceKey) -> Option<SftpConfig> {
        let (host_key, remote_dir, existing_id) = {
            let guard = self.instances.read();
            let pane = guard.get(&key)?;
            let host = pane.snap.connection.label()?.to_string();
            let existing = pane.snap.current_dir_bookmark().map(|b| b.id.clone());
            (host, pane.snap.remote_dir.clone(), existing)
        };
        if let Some(id) = existing_id {
            self.remove_bookmark(key, &id)
        } else {
            let label = default_label_for_path(&remote_dir);
            let _ = host_key;
            self.add_bookmark(key, &label, &remote_dir)
        }
    }

    pub fn add_bookmark(
        &self,
        key: SftpInstanceKey,
        label: &str,
        remote_path: &str,
    ) -> Option<SftpConfig> {
        let host_key = self.host_key_for_instance(key)?;
        let (bm, out_cfg) = {
            let mut cfg = self.config.write();
            let bm = add_or_update_bookmark(&mut cfg.bookmarks, &host_key, label, remote_path);
            (bm, cfg.clone())
        };
        self.sync_all_instance_bookmarks(&out_cfg);
        self.set_banner(
            key,
            false,
            pawsh_core::global_i18n().fmt(SftpKey::notice_bookmark_added(&bm.label)),
        );
        Some(out_cfg)
    }

    pub fn remove_bookmark(&self, key: SftpInstanceKey, bookmark_id: &str) -> Option<SftpConfig> {
        let host_key = self.host_key_for_instance(key)?;
        let out_cfg = {
            let mut cfg = self.config.write();
            if !remove_bookmark(&mut cfg.bookmarks, &host_key, bookmark_id) {
                return None;
            }
            cfg.clone()
        };
        self.sync_all_instance_bookmarks(&out_cfg);
        self.set_banner(
            key,
            false,
            pawsh_core::global_i18n()
                .msg(SftpKey::NoticeBookmarkRemoved)
                .into_owned(),
        );
        Some(out_cfg)
    }

    pub fn rename_bookmark(
        &self,
        key: SftpInstanceKey,
        bookmark_id: &str,
        new_label: &str,
    ) -> Option<SftpConfig> {
        let host_key = self.host_key_for_instance(key)?;
        let out_cfg = {
            let mut cfg = self.config.write();
            if !rename_bookmark(&mut cfg.bookmarks, &host_key, bookmark_id, new_label) {
                return None;
            }
            cfg.clone()
        };
        self.sync_all_instance_bookmarks(&out_cfg);
        self.set_banner(
            key,
            false,
            pawsh_core::global_i18n().fmt(SftpKey::notice_bookmark_renamed(new_label.trim())),
        );
        Some(out_cfg)
    }

    pub(super) fn sync_all_instance_bookmarks(&self, cfg: &SftpConfig) {
        let mut instances = self.instances.write();
        for pane in instances.values_mut() {
            pane.sync_bookmarks(cfg);
        }
    }

    // -----------------------------------------------------------------------
    // Drag-Out Download State
    // -----------------------------------------------------------------------

    pub fn start_drag_out(&self, payload: RemoteDragPayload) {
        let key = payload.source_key;
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.drag_out.active_drag = Some(payload);
        }
        self.bump_revision();
    }

    pub fn cancel_drag_out(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.drag_out.active_drag = None;
        }
        self.bump_revision();
    }

    /// Handles dropping dragged remote files/folders onto a local directory (or staging dropzone).
    pub fn drop_remote_to_local_dir(
        self: &Arc<Self>,
        source_key: SftpInstanceKey,
        entries: Vec<SftpDirEntry>,
        target_dir: &Path,
    ) {
        let normalized_dir = normalize_local_path_buf(target_dir.to_path_buf());
        if let Some(pane) = self.instances.write().get_mut(&source_key) {
            pane.snap.drag_out.active_drag = None;
            if !normalized_dir.as_os_str().is_empty() {
                pane.snap.drag_out.last_staged_dir = Some(normalized_dir.clone());
            }
        }
        if entries.is_empty() || normalized_dir.as_os_str().is_empty() {
            self.bump_revision();
            return;
        }
        let dir_label = normalized_dir.display().to_string();
        if entries.len() == 1 {
            let name = entries[0].name.clone();
            self.set_banner(
                source_key,
                false,
                pawsh_core::global_i18n()
                    .fmt(SftpKey::notice_drag_download_started(&name, &dir_label)),
            );
        }
        for entry in entries {
            self.spawn_download_to_dir(source_key, entry, normalized_dir.clone());
        }
    }
}
