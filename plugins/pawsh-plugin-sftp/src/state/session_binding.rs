//! Bound SSH session lifecycle, CWD following (OSC 7 / prompt hints), and test session helpers.

use super::SftpSharedState;
use super::types::SftpConnectionState;
use super::types::SftpInstanceKey;
use super::types::SftpSessionPane;
use super::watchers::resolve_remote_cwd_path;
#[cfg(test)]
use crate::transfers::normalize_remote_path;
use pawsh_core::SessionId;
use pawsh_ssh::LiveSshSession;
use pawsh_ssh::SftpBinding;
#[cfg(test)]
use pawsh_ssh::SftpClient;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl SftpSharedState {
    /// Records the latest OSC 7 / 9;9 / 1337 terminal CWD for `session_id` and automatically
    /// navigates any connected bound SFTP pane with `follow_terminal_cwd == true`, expanding `~`
    /// against each pane's `remote_home` and guarding cleanly against redundant fetches.
    pub fn handle_session_cwd_updated(
        self: &Arc<Self>,
        session_id: SessionId,
        raw_cwd: &str,
    ) -> bool {
        let Some(parsed) = resolve_remote_cwd_path(raw_cwd, None) else {
            return false;
        };

        self.osc7_authoritative_sessions.write().insert(session_id);
        self.session_cwds.write().insert(session_id, parsed.clone());
        self.apply_followed_cwd_for_session(session_id, &parsed)
    }

    /// Observes a prompt-derived CWD hint (e.g. from `WorkspaceRenderView::active_cursor`) for
    /// non-local SSH sessions when authoritative OSC 7 CWD has not been emitted.
    ///
    /// Edge-triggered on prompt hint changes to stay lock-free/allocation-free across steady
    /// frames. When live SSH exec CWD probing is active for `session_id`, wakes the canonical
    /// probe instead of overwriting with a potentially symlinked prompt path.
    pub fn observe_prompt_cwd_hint(self: &Arc<Self>, session_id: SessionId, raw_hint: &str) {
        if self
            .osc7_authoritative_sessions
            .read()
            .contains(&session_id)
        {
            return;
        }
        if self.session_registry.get(session_id).is_none() {
            return;
        }
        let Some(parsed) = resolve_remote_cwd_path(raw_hint, None) else {
            return;
        };
        if self
            .last_prompt_hints
            .read()
            .get(&session_id)
            .map(String::as_str)
            == Some(parsed.as_str())
        {
            return;
        }
        self.last_prompt_hints
            .write()
            .insert(session_id, parsed.clone());

        if self.exec_cwd_active_sessions.read().contains(&session_id) {
            self.wake_bound_sync_for_session(session_id);
            return;
        }

        self.session_cwds.write().insert(session_id, parsed.clone());
        let _ = self.apply_followed_cwd_for_session(session_id, &parsed);
    }

    pub(super) fn apply_followed_cwd_for_session(
        self: &Arc<Self>,
        session_id: SessionId,
        cwd_or_tilde: &str,
    ) -> bool {
        let targets: Vec<(SftpInstanceKey, String)> = {
            let mut guard = self.instances.write();
            let mut navs = Vec::new();
            for (&key, pane) in guard.iter_mut() {
                if !pane.snap.follow_terminal_cwd
                    || pane.snap.bound_session_id != Some(session_id)
                    || !pane.snap.connection.is_connected()
                {
                    continue;
                }
                let Some(resolved) =
                    resolve_remote_cwd_path(cwd_or_tilde, Some(&pane.snap.remote_home))
                else {
                    continue;
                };
                if pane.snap.remote_dir == resolved {
                    // Terminal CWD now matches the displayed directory: record it as the latest
                    // followed CWD so leaving it later (e.g. `cd ..`) triggers navigation cleanly.
                    pane.last_followed_cwd = Some((session_id, resolved));
                    continue;
                }
                if pane.last_followed_cwd.as_ref() == Some(&(session_id, resolved.clone())) {
                    continue;
                }
                pane.last_followed_cwd = Some((session_id, resolved.clone()));
                navs.push((key, resolved));
            }
            navs
        };

        if targets.is_empty() {
            return false;
        }
        for (key, target_dir) in targets {
            self.spawn_follow_cwd_remote(key, session_id, &target_dir);
        }
        true
    }

    /// Wakes the background bound sync watcher for `key` to check CWD & remote file changes now.
    pub fn wake_bound_sync(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.read().get(&key) {
            pane.sync_wake.notify_one();
        }
    }

    /// Wakes all connected bound SFTP instances currently attached to `session_id`.
    pub fn wake_bound_sync_for_session(&self, session_id: SessionId) {
        let guard = self.instances.read();
        for pane in guard.values() {
            if pane.snap.bound_session_id == Some(session_id) && pane.snap.connection.is_connected()
            {
                pane.sync_wake.notify_one();
            }
        }
    }

    /// Wakes all connected bound SFTP instances (e.g. after switching back to an SFTP tab).
    pub fn wake_all_bound_syncs(&self) {
        let guard = self.instances.read();
        for (&key, pane) in &*guard {
            if !key.is_standalone() && pane.snap.connection.is_connected() {
                pane.sync_wake.notify_one();
            }
        }
    }

    /// Handles a session transitioning to `ConnectionState::Connected`, clearing transient attach
    /// failures, resetting exec CWD probe backoff, and waking bound sync watchers.
    pub fn handle_session_connected(&self, session_id: SessionId) {
        self.exec_cwd_active_sessions.write().remove(&session_id);
        {
            let mut guard = self.instances.write();
            for pane in guard.values_mut() {
                if pane.snap.bound_session_id == Some(session_id) {
                    if matches!(pane.snap.connection, SftpConnectionState::Error(_))
                        && pane.auto_attach_suppressed_for == Some(session_id)
                    {
                        pane.auto_attach_suppressed_for = None;
                    }
                    pane.exec_cwd_reset.fetch_add(1, Ordering::AcqRel);
                    if pane.snap.connection.is_connected() {
                        pane.sync_wake.notify_one();
                    }
                }
            }
        }
        self.bump_revision();
    }

    /// Returns whether authoritative OSC 7 / 9;9 / 1337 CWD updates have been observed for `session_id`.
    pub fn is_osc7_authoritative(&self, session_id: SessionId) -> bool {
        self.osc7_authoritative_sessions
            .read()
            .contains(&session_id)
    }

    /// Returns the last observed terminal CWD for `session_id`, if any.
    pub fn tracked_session_cwd(&self, session_id: SessionId) -> Option<String> {
        self.session_cwds.read().get(&session_id).cloned()
    }

    /// Test helper: injects a connected bound state without opening a real SSH socket so unit
    /// tests can deterministically verify follow-CWD, bookmarks, and modal state machines.
    #[cfg(test)]
    pub(crate) fn set_bound_connected_for_test(
        &self,
        key: SftpInstanceKey,
        sid: SessionId,
        host_label: &str,
        remote_dir: &str,
    ) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.connect_seq = pane.connect_seq.wrapping_add(1);
        pane.nav_seq = pane.nav_seq.wrapping_add(1);
        pane.snap.bound_session_id = Some(sid);
        pane.snap.connection = SftpConnectionState::Connected {
            label: host_label.to_string(),
            binding: SftpBinding::BoundToSession(sid),
            epoch: 1,
        };
        pane.snap.remote_home = normalize_remote_path(remote_dir);
        pane.snap.remote_dir = normalize_remote_path(remote_dir);
        pane.sync_bookmarks(&cfg);
    }

    /// Test helper: injects a connected bound state backed by a live/mock [`SftpClient`] (e.g.
    /// `SftpClient::from_stream`) so tests can deterministically verify live directory sync.
    #[cfg(test)]
    pub(crate) fn set_bound_connected_with_client_for_test(
        &self,
        key: SftpInstanceKey,
        sid: SessionId,
        host_label: &str,
        remote_dir: &str,
        client: SftpClient,
    ) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.connect_seq = pane.connect_seq.wrapping_add(1);
        pane.nav_seq = pane.nav_seq.wrapping_add(1);
        pane.client = Some(Arc::new(client));
        pane.snap.bound_session_id = Some(sid);
        pane.snap.connection = SftpConnectionState::Connected {
            label: host_label.to_string(),
            binding: SftpBinding::BoundToSession(sid),
            epoch: 1,
        };
        pane.snap.remote_home = normalize_remote_path(remote_dir);
        pane.snap.remote_dir = normalize_remote_path(remote_dir);
        pane.sync_bookmarks(&cfg);
    }

    #[cfg(test)]
    pub(crate) fn client_for_test(&self, key: SftpInstanceKey) -> Option<Arc<SftpClient>> {
        self.instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
    }

    /// Synchronizes the bound right-drawer or bound workspace tab with the active SSH session.
    pub fn sync_bound_session_from_view(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        active_session_id: Option<SessionId>,
    ) {
        if let Some(sid) = active_session_id
            && self.session_registry.get(sid).is_some()
        {
            *self.last_active_ssh_session.write() = Some(sid);
        }

        let target_sid = match key {
            SftpInstanceKey::Standalone => return,
            SftpInstanceKey::BoundTab(fixed_sid) => Some(fixed_sid),
            SftpInstanceKey::BoundDrawer => {
                let (follow, locked_sid) = {
                    let mut guard = self.instances.write();
                    let cfg = self.config.read().clone();
                    let pane = guard
                        .entry(key)
                        .or_insert_with(|| SftpSessionPane::new(key, &cfg));
                    (pane.snap.follow_active_ssh, pane.snap.bound_session_id)
                };
                if follow {
                    active_session_id
                        .filter(|sid| self.session_registry.get(*sid).is_some())
                        .or_else(|| {
                            locked_sid.filter(|sid| self.session_registry.get(*sid).is_some())
                        })
                } else {
                    locked_sid
                }
            }
        };

        let Some(sid) = target_sid else {
            return;
        };

        if self.needs_bound_attach(key, sid)
            && self
                .session_registry
                .get(sid)
                .is_some_and(|l| l.is_connected())
        {
            self.spawn_attach_bound(key, sid);
        }
    }

    /// Returns `true` when `key` should automatically attach to `sid`, returning `false` if the
    /// instance is already connected/connecting/errored on `sid` or was explicitly disconnected.
    pub fn needs_bound_attach(&self, key: SftpInstanceKey, sid: SessionId) -> bool {
        let guard = self.instances.read();
        match guard.get(&key) {
            Some(pane) => {
                let already_same = pane.snap.bound_session_id == Some(sid);
                let settled_for_same = already_same
                    && (matches!(
                        pane.snap.connection,
                        SftpConnectionState::Connected { .. }
                            | SftpConnectionState::Connecting { .. }
                            | SftpConnectionState::Reconnecting { .. }
                            | SftpConnectionState::Error(_)
                    ) || pane.auto_attach_suppressed_for == Some(sid));
                !settled_for_same
            }
            None => true,
        }
    }

    #[cfg(test)]
    pub(crate) fn set_bound_error_for_test(&self, key: SftpInstanceKey, sid: SessionId, err: &str) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.snap.bound_session_id = Some(sid);
        pane.auto_attach_suppressed_for = Some(sid);
        pane.snap.connection = SftpConnectionState::Error(err.to_string());
    }

    pub fn last_active_ssh_session(&self) -> Option<SessionId> {
        self.last_active_ssh_session
            .read()
            .filter(|sid| self.session_registry.get(*sid).is_some())
            .or_else(|| {
                self.session_registry
                    .list()
                    .into_iter()
                    .find(LiveSshSession::is_connected)
                    .map(|s| s.session_id())
            })
    }

    pub fn handle_session_closed(&self, closed_id: SessionId) {
        if *self.last_active_ssh_session.read() == Some(closed_id) {
            *self.last_active_ssh_session.write() = None;
        }
        self.session_cwds.write().remove(&closed_id);
        self.osc7_authoritative_sessions.write().remove(&closed_id);
        self.exec_cwd_active_sessions.write().remove(&closed_id);
        self.last_prompt_hints.write().remove(&closed_id);

        let mut changed = false;
        let mut keys_to_cancel_conflicts = Vec::new();
        let mut edit_sessions_to_drop = Vec::new();
        let mut preview_files_to_cleanup = Vec::new();
        {
            let mut guard = self.instances.write();
            for (&key, pane) in guard.iter_mut() {
                if pane.auto_attach_suppressed_for == Some(closed_id) {
                    pane.auto_attach_suppressed_for = None;
                }
                if pane
                    .last_followed_cwd
                    .as_ref()
                    .is_some_and(|(sid, _)| *sid == closed_id)
                {
                    pane.last_followed_cwd = None;
                }
                if pane.snap.bound_session_id == Some(closed_id)
                    && matches!(
                        pane.snap.connection,
                        SftpConnectionState::Connected {
                            binding: SftpBinding::BoundToSession(_),
                            ..
                        } | SftpConnectionState::Connecting { .. }
                            | SftpConnectionState::Reconnecting { .. }
                            | SftpConnectionState::Error(_)
                    )
                {
                    pane.connect_seq = pane.connect_seq.wrapping_add(1);
                    pane.nav_seq = pane.nav_seq.wrapping_add(1);
                    pane.abort_watcher();
                    pane.cancel_search();
                    pane.cancel_compare();
                    pane.snap.compare = None;
                    pane.snap.operation_dialog = None;
                    edit_sessions_to_drop.extend(pane.cleanup_all_remote_edits());
                    if let Some(paths) = pane.take_preview_temp_files() {
                        preview_files_to_cleanup.push(paths);
                    }
                    pane.client = None;
                    if key.is_drawer() {
                        pane.snap.bound_session_id = None;
                    }
                    pane.snap.connection = SftpConnectionState::Disconnected;
                    pane.snap.remote_entries.clear();
                    pane.snap.bookmarks.clear();
                    pane.clear_remote_selection();
                    pane.clear_pending_delete();
                    pane.close_context_menu();
                    keys_to_cancel_conflicts.push(key);
                    changed = true;
                }
            }
            if changed {
                let any_preview = guard.values().any(|p| p.snap.preview.is_some());
                self.has_open_preview.store(any_preview, Ordering::Release);
                Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
                Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            }
        }
        for key in keys_to_cancel_conflicts {
            self.conflicts.cancel_for_instance(key);
        }
        self.spawn_cleanup_edit_sessions(edit_sessions_to_drop);
        self.spawn_cleanup_preview_files(preview_files_to_cleanup);
        if changed {
            self.bump_revision();
        }
    }
}
