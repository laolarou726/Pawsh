//! Remote recursive search, external remote file editing with auto-upload, and built-in preview.

use super::SftpSharedState;
use super::types::ActiveRemoteEditRuntime;
use super::types::ActiveRemoteEditSnapshot;
use super::types::RemoteEditId;
use super::types::RemoteEditSlot;
use super::types::RemoteEditSyncStatus;
use super::types::SftpInstanceKey;
use super::types::SftpSessionPane;
use super::watchers::RemoteEditSyncArgs;
use super::watchers::RemoteEditWatcherArgs;
use super::watchers::spawn_remote_edit_watcher;
use super::watchers::sync_remote_edit_once;
use crate::i18n::SftpKey;
use crate::preview::MAX_PREVIEW_IMAGE_BYTES;
use crate::preview::MAX_PREVIEW_TEXT_BYTES;
use crate::preview::PreviewContentKind;
use crate::preview::PreviewFileHint;
use crate::preview::RemotePreviewState;
use crate::preview::classify_preview_extension;
use crate::preview::is_probably_binary;
use crate::preview::launch_external_editor;
use crate::transfer_ops::format_sftp_error;
use crate::transfer_ops::write_preview_image_temp;
use crate::transfers::remote_parent_path;
use pawsh_ssh::DEFAULT_REMOTE_EDIT_MAX_BYTES;
use pawsh_ssh::RemoteFileEditSession;
use pawsh_ssh::RemoteSearchMatch;
use pawsh_ssh::RemoteSearchOptions;
use pawsh_ssh::SftpDirEntry;
use pawsh_ssh::SftpError;
use pawsh_ssh::TransferCancelToken;
use pawsh_ssh::search_remote;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

impl SftpSharedState {
    // -----------------------------------------------------------------------
    // Remote Search
    // -----------------------------------------------------------------------

    pub fn toggle_remote_search(&self, key: SftpInstanceKey) {
        let mut guard = self.instances.write();
        let cfg = self.config.read().clone();
        let pane = guard
            .entry(key)
            .or_insert_with(|| SftpSessionPane::new(key, &cfg));
        pane.snap.remote_search.open = !pane.snap.remote_search.open;
        if !pane.snap.remote_search.open {
            pane.cancel_search();
        }
        drop(guard);
        self.bump_revision();
    }

    pub fn cycle_remote_search_mode(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.remote_search.mode = pane.snap.remote_search.mode.next();
        }
        self.bump_revision();
    }

    pub fn toggle_remote_search_case(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.remote_search.case_sensitive = !pane.snap.remote_search.case_sensitive;
        }
        self.bump_revision();
    }

    pub fn toggle_remote_search_hidden(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.snap.remote_search.include_hidden = !pane.snap.remote_search.include_hidden;
        }
        self.bump_revision();
    }

    pub fn cancel_remote_search(&self, key: SftpInstanceKey) {
        if let Some(pane) = self.instances.write().get_mut(&key) {
            pane.cancel_search();
        }
        self.bump_revision();
    }

    pub fn spawn_remote_search(self: &Arc<Self>, key: SftpInstanceKey) {
        let (client, options, cancel) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            pane.cancel_search();
            let Some(client) = pane.client.clone() else {
                pane.snap.remote_search.error = Some(
                    pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorNotConnected)
                        .into_owned(),
                );
                drop(guard);
                self.bump_revision();
                return;
            };

            let rs = &mut pane.snap.remote_search;
            let fn_q = rs.filename_query.trim().to_string();
            let ct_q = rs.content_query.trim().to_string();
            if fn_q.is_empty() && ct_q.is_empty() {
                rs.report = None;
                rs.error = None;
                drop(guard);
                self.bump_revision();
                return;
            }

            let mut opts = RemoteSearchOptions::new(pane.snap.remote_dir.clone())
                .with_include_hidden(rs.include_hidden);
            if !fn_q.is_empty() {
                opts = opts.with_filename_pattern(rs.mode.build_pattern(&fn_q, rs.case_sensitive));
            }
            if !ct_q.is_empty() {
                opts = opts.with_content_pattern(rs.mode.build_pattern(&ct_q, rs.case_sensitive));
            }
            let cancel = TransferCancelToken::new();
            pane.search_cancel = Some(cancel.clone());
            rs.open = true;
            rs.searching = true;
            rs.error = None;
            (client, opts, cancel)
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let res = search_remote(&client, &options, &cancel).await;
            {
                let mut map = shared.instances.write();
                if let Some(pane) = map.get_mut(&key) {
                    pane.snap.remote_search.searching = false;
                    match res {
                        Ok(report) => {
                            pane.snap.remote_search.report = Some(report);
                            pane.snap.remote_search.error = None;
                        }
                        Err(SftpError::Cancelled) => {
                            pane.snap.remote_search.error = None;
                        }
                        Err(err) => {
                            pane.snap.remote_search.error = Some(format_sftp_error(&err));
                        }
                    }
                }
            }
            shared.bump_revision();
        });
    }

    pub fn jump_to_search_match(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        matched: RemoteSearchMatch,
    ) {
        if matched.metadata.is_dir() {
            self.spawn_navigate_remote(key, &matched.path);
        } else {
            let parent = remote_parent_path(&matched.path);
            self.spawn_navigate_remote(key, &parent);
            self.select_remote(key, matched.path);
        }
    }

    // -----------------------------------------------------------------------
    // Remote External Edit & Auto-Upload
    // -----------------------------------------------------------------------

    pub fn spawn_edit_remote_external(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        if entry.metadata.is_dir() {
            return;
        }
        let (client, editor_cmd, auto_upload, poll_ms) = {
            let guard = self.instances.read();
            let Some(pane) = guard.get(&key) else {
                return;
            };
            let cfg = self.config.read();
            (
                pane.client.clone(),
                cfg.external_editor.clone(),
                cfg.auto_upload_edited_files,
                cfg.remote_edit_poll_interval_ms,
            )
        };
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

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let cancel = TransferCancelToken::new();
            let fetch_res = RemoteFileEditSession::fetch(
                &client,
                &entry.path,
                None,
                DEFAULT_REMOTE_EDIT_MAX_BYTES,
                &cancel,
            )
            .await;
            let session = match fetch_res {
                Ok(sess) => sess,
                Err(err) => {
                    shared.set_banner(key, true, format_sftp_error(&err));
                    return;
                }
            };
            let local_path = session.local_path().to_path_buf();
            let launch_path = local_path.clone();
            let launch_res = tokio::task::spawn_blocking(move || {
                launch_external_editor(editor_cmd.as_deref(), &launch_path)
            })
            .await
            .unwrap_or_else(|err| Err(format!("Failed to launch external editor: {err}")));
            if let Err(err) = launch_res {
                tokio::task::spawn_blocking(move || {
                    if let Err(clean_err) = session.cleanup() {
                        tracing::debug!(%clean_err, "failed to clean up temp edit file after editor launch failure");
                    }
                });
                shared.set_banner(key, true, err);
                return;
            }

            let edit_id = RemoteEditId(shared.next_edit_id.fetch_add(1, Ordering::Relaxed));
            let slot = Arc::new(RemoteEditSlot::new(session));
            let watcher_cancel = cancel.clone();
            let watcher = spawn_remote_edit_watcher(RemoteEditWatcherArgs {
                shared: Arc::clone(&shared),
                key,
                edit_id,
                file_name: entry.name.clone(),
                client: Arc::clone(&client),
                slot: Arc::clone(&slot),
                cancel: watcher_cancel,
                auto_upload,
                poll_interval: Duration::from_millis(poll_ms),
            });

            {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key) {
                    pane.remote_edits.push(ActiveRemoteEditRuntime {
                        snapshot: ActiveRemoteEditSnapshot {
                            id: edit_id,
                            remote_path: entry.path.clone(),
                            file_name: entry.name.clone(),
                            local_path,
                            status: RemoteEditSyncStatus::Watching,
                        },
                        slot,
                        cancel,
                        watcher: Some(watcher),
                    });
                    pane.sync_active_edit_snapshots();
                    pane.snap.status_banner = Some((
                        false,
                        pawsh_core::global_i18n().fmt(SftpKey::notice_edit_opened(&entry.name)),
                    ));
                }
            }
            shared.bump_revision();
        });
    }

    pub fn spawn_sync_remote_edit(
        self: &Arc<Self>,
        key: SftpInstanceKey,
        edit_id: RemoteEditId,
        force_overwrite: bool,
    ) {
        let (client, slot, cancel, file_name) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let Some(client) = pane.client.clone() else {
                return;
            };
            let Some(edit) = pane
                .remote_edits
                .iter_mut()
                .find(|e| e.snapshot.id == edit_id)
            else {
                return;
            };
            edit.snapshot.status = RemoteEditSyncStatus::Uploading;
            let file_name = edit.snapshot.file_name.clone();
            let slot = Arc::clone(&edit.slot);
            let cancel = edit.cancel.clone();
            pane.sync_active_edit_snapshots();
            (client, slot, cancel, file_name)
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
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
                !force_overwrite,
            )
            .await;
        });
    }

    pub fn close_remote_edit(&self, key: SftpInstanceKey, edit_id: RemoteEditId) {
        let removed = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let Some(pos) = pane
                .remote_edits
                .iter()
                .position(|e| e.snapshot.id == edit_id)
            else {
                return;
            };
            let mut item = pane.remote_edits.remove(pos);
            item.stop_watcher();
            let name = item.snapshot.file_name.clone();
            pane.sync_active_edit_snapshots();
            pane.snap.status_banner = Some((
                false,
                pawsh_core::global_i18n().fmt(SftpKey::notice_edit_closed(&name)),
            ));
            item.slot.close_and_take()
        };
        if let Some(session) = removed {
            self.spawn_cleanup_edit_sessions(vec![session]);
        }
        self.bump_revision();
    }

    // -----------------------------------------------------------------------
    // Built-in Lightweight Preview & Quick-Edit Modal
    // -----------------------------------------------------------------------

    pub fn spawn_preview_remote_file(self: &Arc<Self>, key: SftpInstanceKey, entry: SftpDirEntry) {
        if entry.metadata.is_dir() {
            return;
        }
        let (client, old_preview_files) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let old_files = pane.take_preview_temp_files();
            pane.snap.preview = Some(RemotePreviewState::loading(
                entry.path.clone(),
                entry.name.clone(),
                entry.metadata.size,
                entry.metadata.permissions,
                entry.metadata.mtime,
            ));
            self.has_open_preview.store(true, Ordering::Release);
            (pane.client.clone(), old_files)
        };
        if let Some(paths) = old_preview_files {
            self.spawn_cleanup_preview_files(vec![paths]);
        }
        self.bump_revision();

        let Some(client) = client else {
            if let Some(pane) = self.instances.write().get_mut(&key)
                && let Some(ref mut prev) = pane.snap.preview
            {
                prev.kind = PreviewContentKind::Error(
                    pawsh_core::global_i18n()
                        .msg(SftpKey::ErrorNotConnected)
                        .into_owned(),
                );
            }
            self.bump_revision();
            return;
        };

        let hint = classify_preview_extension(&entry.name);
        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let max_bytes = match hint {
                PreviewFileHint::Image(_) => MAX_PREVIEW_IMAGE_BYTES,
                PreviewFileHint::Text(_) | PreviewFileHint::Generic => MAX_PREVIEW_TEXT_BYTES,
            };
            let read_res = client.read_file_bytes(&entry.path, max_bytes).await;
            let next_kind = match read_res {
                Ok(bytes) => match hint {
                    PreviewFileHint::Image(fmt_label) => {
                        match write_preview_image_temp(&entry.name, &bytes).await {
                            Ok((local_dir, local_path)) => PreviewContentKind::Image {
                                local_dir,
                                local_path,
                                format_label: fmt_label.to_string(),
                            },
                            Err(err) => PreviewContentKind::Error(err.to_string()),
                        }
                    }
                    PreviewFileHint::Text(lang) => {
                        if is_probably_binary(&bytes) {
                            PreviewContentKind::Binary
                        } else {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            let cursor = text.len();
                            PreviewContentKind::Text {
                                language: lang.to_string(),
                                original: text.clone(),
                                draft: text,
                                editing: false,
                                cursor,
                            }
                        }
                    }
                    PreviewFileHint::Generic => {
                        if is_probably_binary(&bytes) {
                            PreviewContentKind::Binary
                        } else {
                            let text = String::from_utf8_lossy(&bytes).into_owned();
                            let cursor = text.len();
                            PreviewContentKind::Text {
                                language: "Text".to_string(),
                                original: text.clone(),
                                draft: text,
                                editing: false,
                                cursor,
                            }
                        }
                    }
                },
                Err(err) => PreviewContentKind::Error(format_sftp_error(&err)),
            };

            {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key)
                    && let Some(ref mut prev) = pane.snap.preview
                    && prev.remote_path == entry.path
                {
                    prev.kind = next_kind;
                }
            }
            shared.bump_revision();
        });
    }

    pub fn mutate_preview(
        &self,
        key: SftpInstanceKey,
        f: impl FnOnce(&mut RemotePreviewState) -> bool,
    ) -> bool {
        let changed = {
            let mut guard = self.instances.write();
            guard
                .get_mut(&key)
                .and_then(|pane| pane.snap.preview.as_mut())
                .is_some_and(f)
        };
        if changed {
            self.bump_revision();
        }
        changed
    }

    pub fn close_preview(&self, key: SftpInstanceKey) {
        let cleanup_paths = {
            let mut guard = self.instances.write();
            let paths = guard
                .get_mut(&key)
                .and_then(SftpSessionPane::take_preview_temp_files);
            let any_preview = guard.values().any(|p| p.snap.preview.is_some());
            self.has_open_preview.store(any_preview, Ordering::Release);
            paths
        };
        if let Some(paths) = cleanup_paths {
            self.spawn_cleanup_preview_files(vec![paths]);
        }
        self.bump_revision();
    }

    pub fn spawn_save_preview(self: &Arc<Self>, key: SftpInstanceKey) {
        let (client, remote_path, file_name, permissions, bytes) = {
            let mut guard = self.instances.write();
            let Some(pane) = guard.get_mut(&key) else {
                return;
            };
            let Some(client) = pane.client.clone() else {
                return;
            };
            let Some(ref mut prev) = pane.snap.preview else {
                return;
            };
            let Some(draft) = prev.text_draft().map(str::to_string) else {
                return;
            };
            prev.saving = true;
            prev.save_error = None;
            (
                client,
                prev.remote_path.clone(),
                prev.file_name.clone(),
                prev.permissions,
                draft.into_bytes(),
            )
        };
        self.bump_revision();

        let shared = Arc::clone(self);
        self.tokio_handle().spawn(async move {
            let new_len = bytes.len() as u64;
            let write_res = client.write_file_bytes(&remote_path, &bytes).await;
            if write_res.is_ok()
                && permissions != 0
                && let Err(err) = client
                    .set_permissions(&remote_path, permissions & 0o7777)
                    .await
            {
                tracing::debug!(
                    path = %remote_path,
                    %err,
                    "best-effort permission restore after preview save failed"
                );
            }
            {
                let mut guard = shared.instances.write();
                if let Some(pane) = guard.get_mut(&key)
                    && let Some(ref mut prev) = pane.snap.preview
                    && prev.remote_path == remote_path
                {
                    match write_res {
                        Ok(()) => {
                            prev.mark_saved(new_len);
                            pane.snap.status_banner = Some((
                                false,
                                pawsh_core::global_i18n()
                                    .fmt(SftpKey::notice_preview_saved(&file_name)),
                            ));
                        }
                        Err(ref err) => {
                            let err_msg = format_sftp_error(err);
                            prev.saving = false;
                            prev.save_error = Some(err_msg.clone());
                            pane.snap.status_banner = Some((true, err_msg));
                        }
                    }
                }
            }
            if write_res.is_ok() {
                shared.spawn_refresh_remote(key);
            }
            shared.bump_revision();
        });
    }
}
