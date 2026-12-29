//! Background Tokio watchers (bound sync, epoch reopen, remote edit auto-upload) and path helpers.

use super::SftpSharedState;
use super::types::RemoteEditId;
use super::types::RemoteEditSlot;
use super::types::RemoteEditSyncStatus;
use super::types::SftpConnectionState;
use super::types::SftpInstanceKey;
use crate::i18n::SftpKey;
use crate::transfer_ops::format_sftp_error;
use crate::transfers::normalize_remote_path;
use pawsh_core::SessionId;
use pawsh_plugin_api::SessionCwdUpdate;
use pawsh_ssh::LiveSshSession;
use pawsh_ssh::RemoteEditUploadOutcome;
use pawsh_ssh::SftpClient;
use pawsh_ssh::SftpDirEntry;
use pawsh_ssh::SftpError;
use pawsh_ssh::TransferCancelToken;
use pawsh_ssh::join_remote_path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::task::JoinHandle;

/// Polling cadence for automatic bound SFTP directory & CWD synchronization when open.
const DEFAULT_BOUND_SYNC_INTERVAL: Duration = Duration::from_millis(1500);

/// Relaxed polling cadence for large directories (`> 500` entries) to avoid saturating SFTP.
const LARGE_DIR_BOUND_SYNC_INTERVAL: Duration = Duration::from_millis(3500);

/// Relaxed polling cadence for very large directories (`> 2000` entries).
const HUGE_DIR_BOUND_SYNC_INTERVAL: Duration = Duration::from_millis(6000);

/// Upper bound on a single background directory listing sync RPC.
pub(super) const BOUND_SYNC_LS_TIMEOUT: Duration = Duration::from_secs(5);

/// Upper bound on a single read-only remote shell CWD exec probe.
pub(super) const BOUND_CWD_PROBE_TIMEOUT: Duration = Duration::from_secs(3);

/// Stop retrying remote exec CWD probes for the current SSH connection epoch after this many
/// consecutive unsupported/failed probes (reset automatically on reconnect).
const MAX_CONSECUTIVE_CWD_PROBE_FAILURES: u32 = 3;

/// RAII guard that atomically marks an in-flight flag on acquisition and always clears it on drop.
pub(super) struct AtomicFlagGuard<'a> {
    flag: &'a AtomicBool,
}

impl<'a> AtomicFlagGuard<'a> {
    pub(super) fn try_acquire(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| Self { flag })
    }
}

impl Drop for AtomicFlagGuard<'_> {
    fn drop(&mut self) {
        self.flag.store(false, Ordering::Release);
    }
}

fn looks_like_windows_drive_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Parses an incoming CWD payload (`file://host/path`, POSIX absolute path, or `~`/`~/...`) into
/// a clean POSIX remote path, rejecting Windows drive/UNC paths and relative tokens.
///
/// When `remote_home` is `Some`, expands `~` and `~/...` against it; when `None`, preserves
/// normalized `~` / `~/...` so it can be expanded once the bound SFTP session resolves its home.
pub(crate) fn resolve_remote_cwd_path(raw: &str, remote_home: Option<&str>) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }

    let decoded = if trimmed
        .as_bytes()
        .get(..7)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"file://"))
    {
        SessionCwdUpdate::parse_osc7(SessionId::new(), None, trimmed)?.cwd
    } else {
        trimmed.to_string()
    };

    let path = decoded.trim();
    if path.is_empty() || looks_like_windows_drive_path(path) || path.starts_with("\\\\") {
        return None;
    }

    if path == "~" {
        return Some(remote_home.map_or_else(|| "~".to_string(), normalize_remote_path));
    }
    if let Some(rest) = path.strip_prefix("~/") {
        if let Some(home) = remote_home {
            let joined = join_remote_path(&normalize_remote_path(home), rest);
            return Some(normalize_remote_path(&joined));
        }
        let cleaned_rest = rest.trim_start_matches('/');
        return Some(if cleaned_rest.is_empty() {
            "~".to_string()
        } else {
            format!("~/{cleaned_rest}")
        });
    }
    if !path.starts_with('/') {
        return None;
    }
    Some(normalize_remote_path(path))
}

pub(super) fn remote_entries_changed(current: &[SftpDirEntry], fresh: &[SftpDirEntry]) -> bool {
    if current.len() != fresh.len() {
        return true;
    }
    current.iter().zip(fresh.iter()).any(|(a, b)| {
        a.name != b.name
            || a.path != b.path
            || a.metadata.kind != b.metadata.kind
            || a.metadata.size != b.metadata.size
            || a.metadata.permissions != b.metadata.permissions
            || a.metadata.mtime != b.metadata.mtime
    })
}

fn bound_sync_interval_for_entry_count(count: usize) -> Duration {
    if count > 2_000 {
        HUGE_DIR_BOUND_SYNC_INTERVAL
    } else if count > 500 {
        LARGE_DIR_BOUND_SYNC_INTERVAL
    } else {
        DEFAULT_BOUND_SYNC_INTERVAL
    }
}

pub(super) struct RemoteEditWatcherArgs {
    pub(super) shared: Arc<SftpSharedState>,
    pub(super) key: SftpInstanceKey,
    pub(super) edit_id: RemoteEditId,
    pub(super) file_name: String,
    pub(super) client: Arc<SftpClient>,
    pub(super) slot: Arc<RemoteEditSlot>,
    pub(super) cancel: TransferCancelToken,
    pub(super) auto_upload: bool,
    pub(super) poll_interval: Duration,
}

pub(super) fn spawn_remote_edit_watcher(args: RemoteEditWatcherArgs) -> JoinHandle<()> {
    let RemoteEditWatcherArgs {
        shared,
        key,
        edit_id,
        file_name,
        client,
        slot,
        cancel,
        auto_upload,
        poll_interval,
    } = args;
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Skip immediate first tick right after fetch.
        ticker.tick().await;
        loop {
            ticker.tick().await;
            if cancel.is_cancelled() || !shared.is_active() {
                break;
            }
            if !auto_upload {
                continue;
            }
            let Some(session) = slot.checkout() else {
                continue;
            };
            let has_changes = session.has_local_changes_async().await.unwrap_or(false);
            if let Some(closed_session) = slot.checkin(session) {
                tokio::task::spawn_blocking(move || drop(closed_session));
                break;
            }
            if has_changes {
                sync_remote_edit_once(
                    &RemoteEditSyncArgs {
                        shared: &shared,
                        key,
                        edit_id,
                        file_name: &file_name,
                        client: &client,
                        slot: &slot,
                        cancel: &cancel,
                    },
                    true,
                )
                .await;
            }
        }
    })
}

pub(super) struct RemoteEditSyncArgs<'a> {
    pub(super) shared: &'a Arc<SftpSharedState>,
    pub(super) key: SftpInstanceKey,
    pub(super) edit_id: RemoteEditId,
    pub(super) file_name: &'a str,
    pub(super) client: &'a Arc<SftpClient>,
    pub(super) slot: &'a Arc<RemoteEditSlot>,
    pub(super) cancel: &'a TransferCancelToken,
}

pub(super) async fn sync_remote_edit_once(
    args: &RemoteEditSyncArgs<'_>,
    check_remote_conflict: bool,
) {
    let RemoteEditSyncArgs {
        shared,
        key,
        edit_id,
        file_name,
        client,
        slot,
        cancel,
    } = *args;
    let Some(mut session) = slot.checkout() else {
        return;
    };
    let outcome = session
        .upload_if_modified(client, check_remote_conflict, cancel)
        .await;
    if let Some(closed_session) = slot.checkin(session) {
        tokio::task::spawn_blocking(move || drop(closed_session));
    }

    let mut refresh = false;
    {
        let mut guard = shared.instances.write();
        if let Some(pane) = guard.get_mut(&key)
            && let Some(edit) = pane
                .remote_edits
                .iter_mut()
                .find(|e| e.snapshot.id == edit_id)
        {
            match outcome {
                Ok(RemoteEditUploadOutcome::Unchanged) => {
                    if matches!(edit.snapshot.status, RemoteEditSyncStatus::Uploading) {
                        edit.snapshot.status = RemoteEditSyncStatus::Watching;
                    }
                }
                Ok(RemoteEditUploadOutcome::Uploaded { bytes_written, .. }) => {
                    edit.snapshot.status = RemoteEditSyncStatus::Synced {
                        bytes: bytes_written,
                    };
                    pane.snap.status_banner = Some((
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_edit_uploaded(file_name)),
                    ));
                    refresh = true;
                }
                Ok(RemoteEditUploadOutcome::RemoteModifiedConflict {
                    expected_mtime,
                    current_mtime,
                }) => {
                    edit.snapshot.status = RemoteEditSyncStatus::Conflict {
                        expected_mtime,
                        current_mtime,
                    };
                    pane.snap.status_banner = Some((
                        true,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_edit_conflict(file_name)),
                    ));
                }
                Err(SftpError::Cancelled) => {}
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    edit.snapshot.status = RemoteEditSyncStatus::Error(err_msg.clone());
                    pane.snap.status_banner = Some((true, err_msg));
                }
            }
            pane.sync_active_edit_snapshots();
        }
    }
    shared.bump_revision();
    if refresh {
        shared.spawn_refresh_remote(key);
    }
}

pub(super) struct EpochReopenWatcherArgs<'a> {
    pub(super) shared: Arc<SftpSharedState>,
    pub(super) key: SftpInstanceKey,
    pub(super) expected_connect_seq: u64,
    pub(super) live: &'a LiveSshSession,
    pub(super) client: Arc<SftpClient>,
    pub(super) label: String,
    pub(super) sync_wake: Arc<tokio::sync::Notify>,
    pub(super) exec_cwd_reset: Arc<AtomicU64>,
}

pub(super) fn spawn_epoch_reopen_watcher(args: EpochReopenWatcherArgs<'_>) -> JoinHandle<()> {
    let EpochReopenWatcherArgs {
        shared,
        key,
        expected_connect_seq,
        live,
        client,
        label,
        sync_wake,
        exec_cwd_reset,
    } = args;
    let mut epoch_rx = live.subscribe_epoch();
    let mut last_epoch = *epoch_rx.borrow();

    tokio::spawn(async move {
        while epoch_rx.changed().await.is_ok() {
            let new_epoch = *epoch_rx.borrow();
            if new_epoch <= last_epoch {
                continue;
            }
            last_epoch = new_epoch;
            let still_current = {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key)
                    && pane.connect_seq == expected_connect_seq
                {
                    pane.snap.connection = SftpConnectionState::Reconnecting {
                        label: label.clone(),
                    };
                    true
                } else {
                    false
                }
            };
            if !still_current {
                break;
            }
            shared.bump_revision();

            let reopen_res = client.reopen_channel().await;
            match reopen_res {
                Ok(()) => {
                    let binding = client.binding();
                    let committed = {
                        let mut guard = shared.instances.write();
                        if let Some(pane) = guard.get_mut(&key)
                            && pane.connect_seq == expected_connect_seq
                        {
                            pane.snap.connection = SftpConnectionState::Connected {
                                label: label.clone(),
                                binding,
                                epoch: new_epoch,
                            };
                            pane.snap.status_banner = Some((
                                false,
                                pawsh_core::global_i18n()
                                    .msg(SftpKey::NoticeReopened)
                                    .into_owned(),
                            ));
                            true
                        } else {
                            false
                        }
                    };
                    if !committed {
                        break;
                    }
                    exec_cwd_reset.fetch_add(1, Ordering::AcqRel);
                    shared.bump_revision();
                    shared.spawn_refresh_remote(key);
                    sync_wake.notify_one();
                }
                Err(err) => {
                    let err_msg = format_sftp_error(&err);
                    let mut updated = false;
                    if let Some(pane) = shared.instances.write().get_mut(&key)
                        && pane.connect_seq == expected_connect_seq
                    {
                        pane.snap.connection = SftpConnectionState::Error(err_msg.clone());
                        pane.snap.status_banner = Some((true, err_msg));
                        updated = true;
                    }
                    if !updated {
                        break;
                    }
                    shared.bump_revision();
                }
            }
        }
    })
}

pub(super) struct BoundSyncWatcherArgs {
    pub(super) shared: Arc<SftpSharedState>,
    pub(super) key: SftpInstanceKey,
    pub(super) session_id: SessionId,
    pub(super) expected_connect_seq: u64,
    pub(super) live: LiveSshSession,
    pub(super) client: Arc<SftpClient>,
    pub(super) sync_wake: Arc<tokio::sync::Notify>,
    pub(super) exec_cwd_reset: Arc<AtomicU64>,
}

/// Background synchronization loop for a connected bound SFTP pane (`BoundDrawer` or `BoundTab`):
/// 1. When `follow_terminal_cwd` is enabled and OSC 7 has not been emitted by the remote shell,
///    probes the interactive PTY shell's live working directory via [`LiveSshSession::probe_shell_cwd`]
///    so SFTP follows `cd` commands on standard Linux/macOS/BSD servers automatically.
/// 2. Silently refreshes the displayed remote directory listing over the shared multiplexed
///    `Arc<SftpClient>` (zero contention with transfers/user actions, zero UI flicker/repaint
///    when unchanged) so file creations, deletions, renames, content edits, and permission changes
///    from the terminal appear automatically.
/// 3. Pauses completely when `BoundDrawer` is closed (`0` network traffic while hidden) and wakes
///    immediately on command completion, drawer open, tab focus, or toggle changes.
pub(super) fn spawn_bound_sync_watcher(args: BoundSyncWatcherArgs) -> JoinHandle<()> {
    let BoundSyncWatcherArgs {
        shared,
        key,
        session_id,
        expected_connect_seq,
        live,
        client,
        sync_wake,
        exec_cwd_reset,
    } = args;
    tokio::spawn(async move {
        let mut last_reset_seen = exec_cwd_reset.load(Ordering::Acquire);
        let mut consecutive_cwd_probe_failures = 0u32;
        let mut exec_cwd_disabled = false;

        loop {
            let entry_count = shared
                .instances
                .read()
                .get(&key)
                .map_or(0, |p| p.snap.remote_entries.len());
            let interval = bound_sync_interval_for_entry_count(entry_count);

            let woke_early = tokio::select! {
                () = tokio::time::sleep(interval) => false,
                () = sync_wake.notified() => true,
            };
            if woke_early {
                // Brief settle window so an in-flight shell `cd` or file write finishes before probing.
                tokio::time::sleep(Duration::from_millis(80)).await;
            }

            if !shared.is_active() {
                break;
            }

            let cur_reset = exec_cwd_reset.load(Ordering::Acquire);
            if cur_reset != last_reset_seen {
                last_reset_seen = cur_reset;
                consecutive_cwd_probe_failures = 0;
                exec_cwd_disabled = false;
            }

            let Some((follow_cwd, current_dir, last_followed, nav_seq)) = ({
                let guard = shared.instances.read();
                guard.get(&key).and_then(|pane| {
                    if pane.connect_seq != expected_connect_seq
                        || pane.snap.bound_session_id != Some(session_id)
                    {
                        return None;
                    }
                    Some((
                        pane.snap.follow_terminal_cwd,
                        pane.snap.remote_dir.clone(),
                        pane.last_followed_cwd.clone(),
                        pane.nav_seq,
                    ))
                })
            }) else {
                break;
            };

            if !live.is_connected() {
                continue;
            }
            if key.is_drawer() && !shared.is_drawer_open() {
                continue;
            }

            let is_connected_and_idle = {
                let guard = shared.instances.read();
                guard.get(&key).is_some_and(|pane| {
                    pane.connect_seq == expected_connect_seq
                        && pane.snap.connection.is_connected()
                        && !pane.snap.remote_loading
                })
            };
            if !is_connected_and_idle {
                continue;
            }

            // 1. Live remote shell CWD sync when Follow Terminal CWD is enabled and OSC 7 is absent.
            let mut navigated_this_tick = false;
            if follow_cwd && !exec_cwd_disabled && !shared.is_osc7_authoritative(session_id) {
                if let Ok(Some(probed)) = live.probe_shell_cwd(BOUND_CWD_PROBE_TIMEOUT).await {
                    consecutive_cwd_probe_failures = 0;
                    let norm = normalize_remote_path(&probed);
                    shared.exec_cwd_active_sessions.write().insert(session_id);
                    shared.session_cwds.write().insert(session_id, norm.clone());

                    if norm == current_dir {
                        if last_followed.as_ref() != Some(&(session_id, norm.clone()))
                            && let Some(pane) = shared.instances.write().get_mut(&key)
                            && pane.connect_seq == expected_connect_seq
                            && pane.snap.remote_dir == norm
                        {
                            pane.last_followed_cwd = Some((session_id, norm));
                        }
                    } else if last_followed.as_ref() != Some(&(session_id, norm.clone())) {
                        let ls_res =
                            tokio::time::timeout(BOUND_SYNC_LS_TIMEOUT, client.ls(&norm)).await;
                        if let Ok(Ok(entries)) = ls_res {
                            let committed = {
                                let mut map = shared.instances.write();
                                if let Some(pane) = map.get_mut(&key)
                                    && pane.connect_seq == expected_connect_seq
                                    && pane.nav_seq == nav_seq
                                    && pane.snap.follow_terminal_cwd
                                    && pane.snap.connection.is_connected()
                                {
                                    pane.snap.remote_dir.clone_from(&norm);
                                    pane.snap.remote_entries = entries;
                                    pane.snap.remote_error = None;
                                    pane.clear_remote_selection();
                                    pane.clear_pending_delete();
                                    pane.close_context_menu();
                                    pane.last_followed_cwd = Some((session_id, norm));
                                    SftpSharedState::refresh_open_modal_flag(
                                        &map,
                                        &shared.has_open_modal,
                                    );
                                    SftpSharedState::refresh_open_context_menu_flag(
                                        &map,
                                        &shared.has_open_context_menu,
                                    );
                                    true
                                } else {
                                    false
                                }
                            };
                            if committed {
                                shared.bump_revision();
                                navigated_this_tick = true;
                            }
                        }
                    }
                } else {
                    consecutive_cwd_probe_failures =
                        consecutive_cwd_probe_failures.saturating_add(1);
                    if consecutive_cwd_probe_failures >= MAX_CONSECUTIVE_CWD_PROBE_FAILURES {
                        exec_cwd_disabled = true;
                        shared.exec_cwd_active_sessions.write().remove(&session_id);
                    }
                }
            }

            if navigated_this_tick {
                continue;
            }

            // 2. Non-flickering live remote directory file-list sync.
            let _ = shared.sync_remote_dir_once(key).await;
        }
    })
}
