//! Local & remote directory navigation, bound/standalone SFTP connections, and remote mutations.

use super::SftpSharedState;
use super::types::SftpActiveInput;
use super::types::SftpConnectionState;
use super::types::SftpInstanceKey;
use super::types::SftpSessionPane;
use super::watchers::AtomicFlagGuard;
use super::watchers::BOUND_CWD_PROBE_TIMEOUT;
use super::watchers::BOUND_SYNC_LS_TIMEOUT;
use super::watchers::BoundSyncWatcherArgs;
use super::watchers::EpochReopenWatcherArgs;
use super::watchers::remote_entries_changed;
use super::watchers::resolve_remote_cwd_path;
use super::watchers::spawn_bound_sync_watcher;
use super::watchers::spawn_epoch_reopen_watcher;
use crate::i18n::SftpKey;
use crate::local_fs::LocalParentTarget;
use crate::local_fs::drives_to_local_entries;
use crate::local_fs::enumerate_windows_drives;
use crate::local_fs::normalize_local_path_buf;
use crate::local_fs::resolve_local_parent;
use crate::selection::is_selectable_remote_entry;
use crate::transfer_ops::format_sftp_error;
use crate::transfer_ops::read_local_dir_async;
use crate::transfers::format_permissions_octal;
use crate::transfers::normalize_remote_path;
use crate::transfers::parse_quick_connect_target;
use pawsh_core::SessionId;
use pawsh_ssh::SftpClient;
use pawsh_ssh::SftpDirEntry;
use pawsh_ssh::SshConnectOptions;
use pawsh_ssh::SshProfile;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl SftpSharedState {
    // -----------------------------------------------------------------------
    // Local & Remote Navigation
    // -----------------------------------------------------------------------

    pub fn navigate_local(self: &Arc<Self>, key: SftpInstanceKey, path: PathBuf) {
        let normalized = normalize_local_path_buf(path);
        let clear_focus = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.local_dir = normalized;
            pane.snap.local_showing_drives = false;
            pane.clear_local_selection();
            pane.close_context_menu();
            pane.snap.local_error = None;
            let cleared = if matches!(pane.snap.active_input, SftpActiveInput::LocalPath) {
                pane.snap.active_input = SftpActiveInput::None;
                pane.snap.input_edit.clear();
                pane.snap.input_buffer.clear();
                true
            } else {
                false
            };
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            cleared
        };
        if clear_focus && *self.focused_instance.read() == Some(key) {
            *self.focused_instance.write() = None;
            self.has_focused_input.store(false, Ordering::Release);
        }
        self.spawn_refresh_local(key);
    }

    /// Switches the local pane to the virtual Windows Drives ("This PC") root view listing all
    /// available logical drives (`C:\`, `D:\`, `E:\`, ...).
    pub fn navigate_local_drives(self: &Arc<Self>, key: SftpInstanceKey) {
        let clear_focus = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.snap.local_showing_drives = true;
            pane.clear_local_selection();
            pane.close_context_menu();
            pane.snap.local_error = None;
            let cleared = if matches!(pane.snap.active_input, SftpActiveInput::LocalPath) {
                pane.snap.active_input = SftpActiveInput::None;
                pane.snap.input_edit.clear();
                pane.snap.input_buffer.clear();
                true
            } else {
                false
            };
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            cleared
        };
        if clear_focus && *self.focused_instance.read() == Some(key) {
            *self.focused_instance.write() = None;
            self.has_focused_input.store(false, Ordering::Release);
        }
        self.spawn_refresh_local(key);
    }

    /// Steps one level up in the local file browser, climbing above a Windows drive or UNC share
    /// root into the virtual Drives list so users can switch disks effortlessly.
    pub fn navigate_local_up(self: &Arc<Self>, key: SftpInstanceKey) {
        let snap = self.ensure_instance(key);
        match resolve_local_parent(&snap.local_dir, snap.local_showing_drives) {
            LocalParentTarget::Directory(parent) => self.navigate_local(key, parent),
            LocalParentTarget::DrivesRoot => self.navigate_local_drives(key),
            LocalParentTarget::None => {}
        }
    }

    /// Asynchronously reads the local directory (or Windows logical drives list) on Tokio
    /// without ever blocking the GPUI UI thread.
    pub fn spawn_refresh_local(self: &Arc<Self>, key: SftpInstanceKey) {
        let (dir, showing_drives, expected_local_nav_seq) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.local_nav_seq = pane.local_nav_seq.wrapping_add(1);
            pane.snap.local_loading = true;
            pane.snap.local_error = None;
            (
                pane.snap.local_dir.clone(),
                pane.snap.local_showing_drives,
                pane.local_nav_seq,
            )
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let drives = tokio::task::spawn_blocking(enumerate_windows_drives)
                .await
                .unwrap_or_default();
            let result = if showing_drives {
                Ok(drives_to_local_entries(&drives))
            } else {
                read_local_dir_async(&dir).await
            };
            let mut guard = shared.instances.write();
            if let Some(pane) = guard.get_mut(&key)
                && pane.local_nav_seq == expected_local_nav_seq
                && pane.snap.local_showing_drives == showing_drives
                && (showing_drives || pane.snap.local_dir == dir)
            {
                pane.snap.local_loading = false;
                pane.snap.local_drives = drives;
                match result {
                    Ok(entries) => {
                        pane.snap.local_entries = entries;
                        pane.snap.local_error = None;
                        pane.prune_local_selection();
                    }
                    Err(err) => {
                        pane.snap.local_entries.clear();
                        pane.clear_local_selection();
                        pane.snap.local_error = Some(err.to_string());
                    }
                }
            }
            drop(guard);
            shared.bump_revision();
        });
    }

    /// Attaches an SFTP instance directly to a live SSH session (zero re-authentication!),
    /// watches `live.subscribe_epoch()` to reopen the SFTP channel across reconnects, and runs
    /// a background bound sync watcher keeping both remote directory contents and terminal CWD
    /// in sync with the live session.
    pub fn spawn_attach_bound(self: &Arc<Self>, key: SftpInstanceKey, session_id: SessionId) {
        let Some(live) = self.session_registry.get(session_id) else {
            self.set_banner(
                key,
                true,
                "Selected SSH session is no longer connected".to_string(),
            );
            return;
        };
        let label = live.profile().display_address();
        let (follow_cwd, my_connect_seq, sync_wake, exec_cwd_reset, prev_client) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.connect_seq = pane.connect_seq.wrapping_add(1);
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            let seq = pane.connect_seq;
            pane.abort_watcher();
            pane.cancel_search();
            let prev = pane.client.take();
            pane.auto_attach_suppressed_for = None;
            pane.last_followed_cwd = None;
            pane.snap.bound_session_id = Some(session_id);
            pane.snap.connection = SftpConnectionState::Connecting {
                label: label.clone(),
            };
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.snap.status_banner = None;
            (
                pane.snap.follow_terminal_cwd,
                seq,
                Arc::clone(&pane.sync_wake),
                Arc::clone(&pane.exec_cwd_reset),
                prev,
            )
        };
        self.bump_revision();

        if let Some(old_client) = prev_client {
            self.tokio_handle().spawn(async move {
                if let Err(err) = old_client.close().await {
                    tracing::debug!(%err, "failed to close superseded SFTP client");
                }
            });
        }

        let tracked_cwd = if follow_cwd {
            self.session_cwds.read().get(&session_id).cloned()
        } else {
            None
        };
        let osc7_authoritative = self.is_osc7_authoritative(session_id);
        let request_timeout = self.config().request_timeout();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            match SftpClient::from_live_session_with_timeout(live.clone(), request_timeout).await {
                Ok(client) => {
                    let epoch = client.session_epoch();
                    let binding = client.binding();
                    let home = client
                        .realpath(".")
                        .await
                        .unwrap_or_else(|_| "/".to_string());
                    let home_norm = normalize_remote_path(&home);

                    // Resolve the initial directory when Follow Terminal CWD is enabled:
                    // 1. Authoritative OSC 7 CWD if already reported.
                    // 2. Otherwise probe the interactive remote shell's live CWD over `exec`
                    //    so attaching to an already-active SSH session lands directly in its CWD.
                    // 3. Fallback to any prompt-derived CWD hint or the SFTP home directory.
                    let resolved_tracked = tracked_cwd
                        .as_deref()
                        .and_then(|c| resolve_remote_cwd_path(c, Some(&home_norm)));
                    let initial_target_cwd = if follow_cwd {
                        if osc7_authoritative {
                            resolved_tracked
                        } else {
                            match live.probe_shell_cwd(BOUND_CWD_PROBE_TIMEOUT).await {
                                Ok(Some(probed)) => {
                                    let norm = normalize_remote_path(&probed);
                                    shared.exec_cwd_active_sessions.write().insert(session_id);
                                    shared.session_cwds.write().insert(session_id, norm.clone());
                                    Some(norm)
                                }
                                _ => resolved_tracked,
                            }
                        }
                    } else {
                        None
                    };

                    let (start_dir, initial_ls, followed_dir) =
                        if let Some(ref cwd) = initial_target_cwd {
                            match client.ls(cwd).await {
                                Ok(entries) => (cwd.clone(), Ok(entries), Some(cwd.clone())),
                                Err(_) => (home_norm.clone(), client.ls(&home_norm).await, None),
                            }
                        } else {
                            (home_norm.clone(), client.ls(&home_norm).await, None)
                        };

                    let client_arc = Arc::new(client);

                    // Verify this attach attempt has not been superseded before installing watchers.
                    let still_current = shared
                        .instances
                        .read()
                        .get(&key)
                        .is_some_and(|pane| pane.connect_seq == my_connect_seq);
                    if !still_current {
                        if let Err(err) = client_arc.close().await {
                            tracing::debug!(%err, "failed to close superseded SFTP client");
                        }
                        return;
                    }

                    // Watch seamless reconnect epochs and automatically reopen SFTP channel!
                    let watcher = spawn_epoch_reopen_watcher(EpochReopenWatcherArgs {
                        shared: Arc::clone(&shared),
                        key,
                        expected_connect_seq: my_connect_seq,
                        live: &live,
                        client: Arc::clone(&client_arc),
                        label: label.clone(),
                        sync_wake: Arc::clone(&sync_wake),
                        exec_cwd_reset: Arc::clone(&exec_cwd_reset),
                    });

                    // Watch live remote directory contents & terminal CWD changes on the bound session.
                    let sync_watcher = spawn_bound_sync_watcher(BoundSyncWatcherArgs {
                        shared: Arc::clone(&shared),
                        key,
                        session_id,
                        expected_connect_seq: my_connect_seq,
                        live: live.clone(),
                        client: Arc::clone(&client_arc),
                        sync_wake,
                        exec_cwd_reset,
                    });

                    let committed = {
                        let cfg = shared.config.read().clone();
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key)
                            && pane.connect_seq == my_connect_seq
                        {
                            pane.abort_watcher();
                            pane.client = Some(Arc::clone(&client_arc));
                            pane.epoch_watcher = Some(watcher);
                            pane.bound_sync_watcher = Some(sync_watcher);
                            pane.snap.bound_session_id = Some(session_id);
                            pane.snap.connection = SftpConnectionState::Connected {
                                label,
                                binding,
                                epoch,
                            };
                            pane.snap.remote_home = home_norm;
                            pane.snap.remote_dir = start_dir;
                            pane.last_followed_cwd = followed_dir.map(|c| (session_id, c));
                            pane.snap.remote_loading = false;
                            pane.clear_remote_selection();
                            pane.clear_pending_delete();
                            pane.close_context_menu();
                            pane.sync_bookmarks(&cfg);
                            pane.snap.status_banner = Some((
                                false,
                                pawsh_core::global_i18n()
                                    .msg(SftpKey::NoticeAttached)
                                    .into_owned(),
                            ));
                            match initial_ls {
                                Ok(entries) => {
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                }
                                Err(err) => {
                                    let err_msg = format_sftp_error(&err);
                                    pane.snap.remote_error = Some(err_msg.clone());
                                    pane.snap.status_banner = Some((true, err_msg));
                                }
                            }
                            true
                        } else {
                            watcher.abort();
                            sync_watcher.abort();
                            false
                        }
                    };
                    if committed {
                        shared.bump_revision();
                    } else if let Err(err) = client_arc.close().await {
                        tracing::debug!(%err, "failed to close superseded SFTP client");
                    }
                }
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    let mut updated = false;
                    if let Some(pane) = shared.instances.write().get_mut(&key)
                        && pane.connect_seq == my_connect_seq
                    {
                        pane.auto_attach_suppressed_for = Some(session_id);
                        pane.snap.remote_loading = false;
                        pane.snap.connection = SftpConnectionState::Error(err_msg.clone());
                        pane.snap.remote_error = Some(err_msg.clone());
                        pane.snap.status_banner = Some((true, err_msg));
                        updated = true;
                    }
                    if updated {
                        shared.bump_revision();
                    }
                }
            }
        });
    }

    pub fn connect_quick_target(self: &Arc<Self>, key: SftpInstanceKey, raw: &str) {
        match parse_quick_connect_target(raw) {
            Ok(profile) => self.spawn_connect_standalone(key, profile),
            Err(err) => self.set_banner(key, true, err),
        }
    }

    /// Establishes an independent standalone SFTP connection (`SftpClient::connect_standalone`).
    pub fn spawn_connect_standalone(self: &Arc<Self>, key: SftpInstanceKey, profile: SshProfile) {
        let label = profile.display_address();
        let (my_connect_seq, prev_client) = {
            let mut guard = self.instances.write();
            let cfg = self.config.read().clone();
            let pane = guard
                .entry(key)
                .or_insert_with(|| SftpSessionPane::new(key, &cfg));
            pane.connect_seq = pane.connect_seq.wrapping_add(1);
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            let seq = pane.connect_seq;
            pane.abort_watcher();
            pane.cancel_search();
            let prev = pane.client.take();
            pane.snap.bound_session_id = None;
            pane.snap.connection = SftpConnectionState::Connecting {
                label: label.clone(),
            };
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            pane.snap.status_banner = None;
            (seq, prev)
        };
        self.bump_revision();

        if let Some(old_client) = prev_client {
            self.tokio_handle().spawn(async move {
                if let Err(err) = old_client.close().await {
                    tracing::debug!(%err, "failed to close previous standalone SFTP client");
                }
            });
        }

        let request_timeout = self.config().request_timeout();
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let opts = SshConnectOptions::default();
            match SftpClient::connect_standalone_with_timeout(profile, opts, request_timeout).await
            {
                Ok(client) => {
                    let epoch = client.session_epoch();
                    let binding = client.binding();
                    let home = client
                        .realpath(".")
                        .await
                        .unwrap_or_else(|_| "/".to_string());
                    let home_norm = normalize_remote_path(&home);
                    let initial_ls = client.ls(&home_norm).await;
                    let client_arc = Arc::new(client);

                    let committed = {
                        let cfg = shared.config.read().clone();
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key)
                            && pane.connect_seq == my_connect_seq
                        {
                            pane.abort_watcher();
                            pane.client = Some(Arc::clone(&client_arc));
                            pane.snap.connection = SftpConnectionState::Connected {
                                label,
                                binding,
                                epoch,
                            };
                            pane.snap.remote_home = home_norm.clone();
                            pane.snap.remote_dir = home_norm;
                            pane.snap.remote_loading = false;
                            pane.clear_remote_selection();
                            pane.clear_pending_delete();
                            pane.close_context_menu();
                            pane.sync_bookmarks(&cfg);
                            match initial_ls {
                                Ok(entries) => {
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                }
                                Err(err) => {
                                    let err_msg = format_sftp_error(&err);
                                    pane.snap.remote_error = Some(err_msg.clone());
                                    pane.snap.status_banner = Some((true, err_msg));
                                }
                            }
                            true
                        } else {
                            false
                        }
                    };
                    if committed {
                        shared.bump_revision();
                    } else if let Err(err) = client_arc.close().await {
                        tracing::debug!(%err, "failed to close superseded standalone SFTP client");
                    }
                }
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    let mut updated = false;
                    if let Some(pane) = shared.instances.write().get_mut(&key)
                        && pane.connect_seq == my_connect_seq
                    {
                        pane.snap.remote_loading = false;
                        pane.snap.connection = SftpConnectionState::Error(err_msg.clone());
                        pane.snap.remote_error = Some(err_msg.clone());
                        pane.snap.status_banner = Some((true, err_msg));
                        updated = true;
                    }
                    if updated {
                        shared.bump_revision();
                    }
                }
            }
        });
    }

    pub fn disconnect_instance(self: &Arc<Self>, key: SftpInstanceKey) {
        self.conflicts.cancel_for_instance(key);
        let (client_to_close, edit_sessions, preview_files) = {
            let mut guard = self.instances.write();
            if let Some(pane) = guard.get_mut(&key) {
                pane.connect_seq = pane.connect_seq.wrapping_add(1);
                pane.nav_seq = pane.nav_seq.wrapping_add(1);
                pane.abort_watcher();
                pane.cancel_search();
                pane.cancel_compare();
                pane.snap.compare = None;
                pane.snap.operation_dialog = None;
                let edits = pane.cleanup_all_remote_edits();
                let preview_paths = pane.take_preview_temp_files();
                pane.auto_attach_suppressed_for = pane.snap.bound_session_id;
                pane.last_followed_cwd = None;
                pane.snap.connection = SftpConnectionState::Disconnected;
                pane.snap.remote_entries.clear();
                pane.snap.bookmarks.clear();
                pane.snap.remote_loading = false;
                pane.snap.remote_error = None;
                pane.clear_remote_selection();
                pane.clear_pending_delete();
                pane.close_context_menu();
                pane.snap.drag_out.active_drag = None;
                (pane.client.take(), edits, preview_paths)
            } else {
                (None, Vec::new(), None)
            }
        };
        {
            let guard = self.instances.read();
            let any_preview = guard.values().any(|p| p.snap.preview.is_some());
            self.has_open_preview.store(any_preview, Ordering::Release);
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
        }
        self.spawn_cleanup_edit_sessions(edit_sessions);
        if let Some(paths) = preview_files {
            self.spawn_cleanup_preview_files(vec![paths]);
        }
        self.bump_revision();

        if let Some(client) = client_to_close {
            self.tokio_handle().spawn(async move {
                if let Err(err) = client.close().await {
                    tracing::debug!(%err, "failed to close SFTP client on disconnect");
                }
            });
        }
    }

    pub fn spawn_navigate_remote(self: &Arc<Self>, key: SftpInstanceKey, path: &str) {
        let norm = normalize_remote_path(path);
        let (client, expected_connect_seq, expected_nav_seq) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let same_dir = pane.snap.remote_dir == norm;
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            pane.snap.remote_dir.clone_from(&norm);
            pane.close_context_menu();
            if !same_dir {
                pane.clear_remote_selection();
                pane.clear_pending_delete();
            }
            pane.snap.remote_loading = true;
            pane.snap.remote_error = None;
            let res = (pane.client.clone(), pane.connect_seq, pane.nav_seq);
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            res
        };
        self.bump_revision();

        let Some(client) = client else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.ls(&norm).await;
            let mut updated = false;
            let mut map = shared.instances.write();
            if let Some(pane) = map.get_mut(&key)
                && pane.connect_seq == expected_connect_seq
                && pane.nav_seq == expected_nav_seq
                && pane.snap.remote_dir == norm
            {
                pane.snap.remote_loading = false;
                match res {
                    Ok(entries) => {
                        pane.snap.remote_entries = entries;
                        pane.snap.remote_error = None;
                        pane.prune_remote_selection();
                    }
                    Err(err) => {
                        let err_msg = format_sftp_error(&err);
                        pane.snap.remote_error = Some(err_msg.clone());
                        if err.is_timeout() {
                            pane.snap.status_banner = Some((true, err_msg));
                        }
                    }
                }
                Self::refresh_open_modal_flag(&map, &shared.has_open_modal);
                updated = true;
            }
            drop(map);
            if updated {
                shared.bump_revision();
            }
        });
    }

    /// Follows a terminal CWD change cleanly without flashing a loading/error state when a live
    /// SFTP client is attached (atomically committing `remote_dir` + `remote_entries` on `ls`
    /// success), while still updating `remote_dir` synchronously in client-less unit tests.
    pub(super) fn spawn_follow_cwd_remote(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        session_id: SessionId,
        path: &str,
    ) {
        let norm = normalize_remote_path(path);
        let (client, expected_connect_seq, expected_nav_seq) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.nav_seq = pane.nav_seq.wrapping_add(1);
            let client = pane.client.clone();
            let had_no_client = client.is_none();
            if had_no_client {
                // Headless/unit-test bound state without an active SFTP transport: update
                // `remote_dir` synchronously so state-machine assertions observe it immediately.
                pane.snap.remote_dir.clone_from(&norm);
                pane.clear_remote_selection();
                pane.clear_pending_delete();
                pane.close_context_menu();
            }
            let res = (client, pane.connect_seq, pane.nav_seq);
            if had_no_client {
                Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
                Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            }
            res
        };
        let Some(client) = client else {
            self.bump_revision();
            return;
        };

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = tokio::time::timeout(BOUND_SYNC_LS_TIMEOUT, client.ls(&norm)).await;
            let mut updated = false;
            let mut map = shared.instances.write();
            if let Some(pane) = map.get_mut(&key)
                && pane.connect_seq == expected_connect_seq
                && pane.nav_seq == expected_nav_seq
                && pane.snap.connection.is_connected()
            {
                match res {
                    Ok(Ok(entries)) => {
                        pane.snap.remote_dir.clone_from(&norm);
                        pane.snap.remote_entries = entries;
                        pane.snap.remote_loading = false;
                        pane.snap.remote_error = None;
                        pane.clear_remote_selection();
                        pane.clear_pending_delete();
                        pane.close_context_menu();
                        pane.last_followed_cwd = Some((session_id, norm));
                        Self::refresh_open_modal_flag(&map, &shared.has_open_modal);
                        Self::refresh_open_context_menu_flag(&map, &shared.has_open_context_menu);
                        updated = true;
                    }
                    Ok(Err(err)) => {
                        tracing::debug!(
                            path = %norm,
                            %err,
                            "SFTP follow-CWD directory listing failed; retaining current directory"
                        );
                        if pane.last_followed_cwd.as_ref() == Some(&(session_id, norm)) {
                            pane.last_followed_cwd = None;
                        }
                    }
                    Err(_) => {
                        if pane.last_followed_cwd.as_ref() == Some(&(session_id, norm)) {
                            pane.last_followed_cwd = None;
                        }
                    }
                }
            }
            drop(map);
            if updated {
                shared.bump_revision();
            }
        });
    }

    /// Performs a single non-flickering remote directory sync against `key`'s connected SFTP
    /// client, returning `true` when the file list changed (added, removed, renamed, resized,
    /// modified, or permission-changed entries).
    ///
    /// Uses a lock-free `sync_in_flight` atomic guard so background syncs never overlap with
    /// themselves while still running concurrently with active transfers, searches, and user
    /// navigation over the shared `Arc<SftpClient>`.
    pub async fn sync_remote_dir_once(self: &Arc<Self>, key: SftpInstanceKey) -> bool {
        let (client, sync_in_flight, current_dir, expected_connect_seq, expected_nav_seq) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return false;
            };
            if !pane.snap.connection.is_connected() || pane.snap.remote_loading {
                return false;
            }
            let Some(client) = pane.client.clone() else {
                return false;
            };
            (
                client,
                Arc::clone(&pane.sync_in_flight),
                pane.snap.remote_dir.clone(),
                pane.connect_seq,
                pane.nav_seq,
            )
        };

        let Some(_sync_guard) = AtomicFlagGuard::try_acquire(&sync_in_flight) else {
            return false;
        };
        let res = tokio::time::timeout(BOUND_SYNC_LS_TIMEOUT, client.ls(&current_dir)).await;

        let changed = {
            let mut map = self.instances.write();
            let Some(pane) = map.get_mut(&key) else {
                return false;
            };
            if pane.connect_seq != expected_connect_seq
                || pane.nav_seq != expected_nav_seq
                || pane.snap.remote_dir != current_dir
                || !pane.snap.connection.is_connected()
                || pane.snap.remote_loading
            {
                return false;
            }
            match res {
                Ok(Ok(fresh_entries)) => {
                    let entries_changed =
                        remote_entries_changed(&pane.snap.remote_entries, &fresh_entries);
                    let had_error = pane.snap.remote_error.is_some();
                    if !entries_changed && !had_error {
                        false
                    } else {
                        pane.snap.remote_entries = fresh_entries;
                        pane.snap.remote_error = None;
                        pane.prune_remote_selection();
                        Self::refresh_open_modal_flag(&map, &self.has_open_modal);
                        true
                    }
                }
                Ok(Err(err)) if err.is_not_found() => {
                    let err_msg = format_sftp_error(&err);
                    let changed = !pane.snap.remote_entries.is_empty()
                        || pane.snap.remote_error.as_deref() != Some(err_msg.as_str());
                    pane.snap.remote_entries.clear();
                    pane.clear_remote_selection();
                    pane.clear_pending_delete();
                    pane.close_context_menu();
                    pane.snap.remote_error = Some(err_msg);
                    Self::refresh_open_modal_flag(&map, &self.has_open_modal);
                    Self::refresh_open_context_menu_flag(&map, &self.has_open_context_menu);
                    changed
                }
                Ok(Err(err)) => {
                    tracing::debug!(
                        dir = %current_dir,
                        %err,
                        "background SFTP directory sync failed; retaining current snapshot"
                    );
                    false
                }
                Err(_) => {
                    tracing::debug!(
                        dir = %current_dir,
                        "background SFTP directory sync timed out"
                    );
                    false
                }
            }
        };

        if changed {
            self.bump_revision();
        }
        changed
    }

    pub fn spawn_refresh_remote(self: &Arc<Self>, key: SftpInstanceKey) {
        let dir = self
            .instances
            .read()
            .get(&key)
            .map_or_else(|| "/".to_string(), |p| p.snap.remote_dir.clone());
        self.spawn_navigate_remote(key, &dir);
    }

    pub fn spawn_mkdir(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        remote_path: String,
        display_name: String,
    ) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.mkdir(&remote_path, Some(0o755)).await;
            match res {
                Ok(()) => {
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_mkdir(&display_name)),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, format_sftp_error(&err)),
            }
        });
    }

    pub fn spawn_rename(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        old_path: String,
        new_path: String,
        new_name: String,
    ) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.rename(&old_path, &new_path).await;
            match res {
                Ok(()) => {
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_renamed(&new_name)),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, format_sftp_error(&err)),
            }
        });
    }

    pub fn spawn_chmod(self: &Arc<Self>, key: SftpInstanceKey, path: String, mode: u32) {
        let Some(client) = self
            .instances
            .read()
            .get(&key)
            .and_then(|p| p.client.clone())
        else {
            return;
        };
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = client.set_permissions(&path, mode).await;
            match res {
                Ok(()) => {
                    let octal = format_permissions_octal(mode);
                    shared.set_banner(
                        key,
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_chmod(&octal)),
                    );
                    shared.spawn_refresh_remote(key);
                }
                Err(err) => shared.set_banner(key, true, format_sftp_error(&err)),
            }
        });
    }

    pub fn spawn_delete(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        self.spawn_delete_batch(key, vec![entry]);
    }

    /// Deletes one or more remote files and directories reliably (matching single-delete recursive
    /// directory semantics), handling partial failures gracefully, pruning deleted items from
    /// selection, refreshing the directory listing, and showing clear localized feedback.
    pub fn spawn_delete_batch(self: &Arc<Self>, key: SftpInstanceKey, entries: Vec<SftpDirEntry>) {
        let mut seen = HashSet::with_capacity(entries.len());
        let targets: Vec<SftpDirEntry> = entries
            .into_iter()
            .filter(|e| is_selectable_remote_entry(&e.name, &e.path) && seen.insert(e.path.clone()))
            .collect();

        let client = {
            let mut guard = self.instances.write();
            let client = guard.get_mut(&key).and_then(|pane| {
                pane.clear_pending_delete();
                pane.close_context_menu();
                pane.client.clone()
            });
            Self::refresh_open_modal_flag(&guard, &self.has_open_modal);
            Self::refresh_open_context_menu_flag(&guard, &self.has_open_context_menu);
            client
        };
        self.bump_revision();

        if targets.is_empty() {
            return;
        }

        let Some(client) = client else {
            self.set_banner(
                key,
                true,
                pawsh_core::global_i18n()
                    .msg(SftpKey::ErrorNotConnected)
                    .into_owned(),
            );
            return;
        };

        let total = targets.len();
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let mut succeeded_paths: Vec<String> = Vec::with_capacity(total);
            let mut succeeded_names: Vec<String> = Vec::with_capacity(total);
            let mut failed: Vec<(String, String)> = Vec::new();

            for entry in targets {
                let res = if entry.metadata.is_dir() {
                    client.remove_dir_all(&entry.path).await
                } else {
                    client.remove_file(&entry.path).await
                };
                match res {
                    Ok(()) => {
                        succeeded_paths.push(entry.path);
                        succeeded_names.push(entry.name);
                    }
                    Err(err) => {
                        failed.push((entry.name, format_sftp_error(&err)));
                    }
                }
            }

            // Remove deleted items from selection cleanly (leaving any failed items visible/selected).
            if !succeeded_paths.is_empty() {
                let deleted_set: HashSet<&str> =
                    succeeded_paths.iter().map(String::as_str).collect();
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key) {
                    pane.snap
                        .selected_remotes
                        .retain(|p| !deleted_set.contains(p.as_str()));
                    if pane
                        .snap
                        .selected_remote
                        .as_deref()
                        .is_some_and(|p| deleted_set.contains(p))
                    {
                        pane.snap.selected_remote = pane
                            .snap
                            .visible_selectable_remote_paths()
                            .into_iter()
                            .find(|p| pane.snap.selected_remotes.contains(p));
                    }
                    if pane
                        .snap
                        .remote_selection_anchor
                        .as_deref()
                        .is_some_and(|p| deleted_set.contains(p))
                    {
                        pane.snap.remote_selection_anchor = pane.snap.selected_remote.clone();
                    }
                }
            }

            let i18n = pawsh_core::global_i18n();
            let (is_err, banner) = if failed.is_empty() {
                if total == 1 {
                    (
                        false,
                        i18n.fmt(SftpKey::notice_deleted(&succeeded_names[0])),
                    )
                } else {
                    (
                        false,
                        i18n.fmt(SftpKey::notice_deleted_batch(succeeded_names.len())),
                    )
                }
            } else if succeeded_names.is_empty() {
                if total == 1 {
                    (true, failed[0].1.clone())
                } else {
                    let detail = format!("{} ({})", failed[0].0, failed[0].1);
                    (
                        true,
                        i18n.fmt(SftpKey::error_delete_batch_failed(failed.len(), &detail)),
                    )
                }
            } else {
                let detail = format!("{} ({})", failed[0].0, failed[0].1);
                (
                    true,
                    i18n.fmt(SftpKey::notice_delete_partial(
                        succeeded_names.len(),
                        failed.len(),
                        &detail,
                    )),
                )
            };

            shared.set_banner(key, is_err, banner);
            if !succeeded_paths.is_empty() {
                shared.spawn_refresh_remote(key);
            }
        });
    }
}
