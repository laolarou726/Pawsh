//! Non-blocking file picker & bounded concurrent SSH host-group execution launchers
//! for [`SnippetsUiPlugin`].

use crate::OVERLAY_HOST_GROUP_SUMMARY;
use crate::host_group::{
    HostExecBackend, HostGroupExecutionPlan, HostGroupRunTracker, SshHostExecBackend,
    format_run_report_json, format_run_report_markdown, run_host_group_plan,
    validate_preflight_confirmation,
};
use crate::i18n;
use crate::io_format::{
    ExportScope, SnippetExportBundle, SnippetFileFormat, export_bundle, parse_import_bytes,
    preview_import, read_bounded_file, write_export_file,
};
use crate::model::folder_ancestors;
use crate::search::search_snippets;
use crate::state::{HostGroupSummaryUiState, ImportExportModalState, ImportExportTab};
use crate::ui_plugin::SnippetsUiPlugin;
use gpui_kit::{App, PathPromptOptions, SharedString, Window};
use pawsh_plugin_api::{HostAction, OverlayId};
use pawsh_ui::spawn_notify_refresh_task;
use std::sync::Arc;
use std::time::Duration;

impl SnippetsUiPlugin {
    pub(crate) fn start_group_run(
        &mut self,
        plan: HostGroupExecutionPlan,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let run_id = self.shared.next_run_id();
        let tracker = Arc::new(HostGroupRunTracker::new(run_id, plan));
        let profiles = self.shared.ssh_profiles_snapshot();
        let session_reg = self.shared.ssh_session_registry();
        let backend: Arc<dyn HostExecBackend> =
            Arc::new(SshHostExecBackend::new(session_reg, profiles));
        self.shared.set_active_group_run(Some(Arc::clone(&tracker)));

        {
            let mut guard = self.shared.write();
            guard.config.record_use(&tracker.plan().snippet_id);
            guard.group_confirm = None;
            guard.group_summary = HostGroupSummaryUiState::default();
        }

        let rev_handle = tracker.revision_handle();
        let notify = tracker.notify_handle();
        let tracker_for_poll = Arc::clone(&tracker);
        let mut stop_after_rev: Option<u64> = None;
        self.group_refresh_task = Some(spawn_notify_refresh_task(
            notify,
            move || {
                let rev = rev_handle.load(std::sync::atomic::Ordering::Acquire);
                if stop_after_rev == Some(rev) {
                    return None;
                }
                if tracker_for_poll.snapshot().is_finished() {
                    stop_after_rev = Some(rev);
                }
                Some(rev)
            },
            window,
            cx,
        ));

        let tracker_bg = Arc::clone(&tracker);
        if let Some(rt) = self.shared.tokio_handle() {
            rt.spawn(async move {
                run_host_group_plan(tracker_bg, backend).await;
            });
        } else {
            // Fallback off-UI-thread execution if AsyncRuntimeService is absent (e.g. unit harness)
            let tracker_err = Arc::clone(&tracker_bg);
            if let Err(err) = std::thread::Builder::new()
                .name("pawsh-snip-group".to_string())
                .spawn(move || {
                    match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(rt) => rt.block_on(run_host_group_plan(tracker_bg, backend)),
                        Err(rt_err) => {
                            tracker_bg.fail_all_pending(&format!(
                                "Failed to start async runtime for host-group run: {rt_err}"
                            ));
                        }
                    }
                })
            {
                tracker_err
                    .fail_all_pending(&format!("Failed to spawn host-group worker thread: {err}"));
            }
        }

        let save = self.shared.read().save_config_action();
        vec![
            save,
            HostAction::OpenOverlay(OverlayId::new(OVERLAY_HOST_GROUP_SUMMARY)),
            HostAction::NotifyPluginUi,
        ]
    }

    pub(crate) fn spawn_export_picker(&self, window: &mut Window, cx: &mut App) {
        let (bundle, format) = {
            let guard = self.shared.read();
            let io_st = guard.import_export.clone().unwrap_or_default();
            let snippets = match io_st.export_scope {
                ExportScope::All => guard.config.snippets.clone(),
                ExportScope::CurrentView => {
                    search_snippets(&guard.config.snippets, &guard.drawer_filter())
                        .into_iter()
                        .map(|s| s.snippet)
                        .collect()
                }
            };
            let folders = if io_st.export_scope == ExportScope::All {
                guard.config.all_folder_paths()
            } else {
                let mut fset = std::collections::BTreeSet::new();
                for s in &snippets {
                    if let Some(folder) = &s.folder {
                        for anc in folder_ancestors(folder) {
                            fset.insert(anc);
                        }
                    }
                }
                fset.into_iter().collect()
            };
            (
                SnippetExportBundle::from_entries(folders, snippets),
                io_st.export_format,
            )
        };

        let serialized = match export_bundle(&bundle, format) {
            Ok(s) => s,
            Err(err) => {
                let mut guard = self.shared.write();
                if let Some(io) = guard.import_export.as_mut() {
                    io.error = Some(err.to_string());
                }
                return;
            }
        };
        let snippet_count = bundle.snippets.len();
        let dir = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let suggested = format.suggested_filename();
        let rx = cx.prompt_for_new_path(&dir, Some(suggested));
        let shared = Arc::clone(&self.shared);
        let win_handle = window.window_handle();

        cx.spawn(async move |cx| {
            let chosen = match rx.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(err)) => {
                    let err_text = err.to_string();
                    let msg = pawsh_core::global_i18n()
                        .fmt(i18n::SnippetsKey::err_open_save_dialog(err_text.as_str()));
                    if let Some(io) = shared.write().import_export.as_mut() {
                        io.error = Some(msg);
                    }
                    let _ = win_handle.update(cx, |_, window, _| window.refresh());
                    return;
                }
            };

            let write_path = chosen.clone();
            let write_res = cx
                .background_executor()
                .spawn(async move { write_export_file(&write_path, &serialized) })
                .await;

            let file_label = chosen.file_name().map_or_else(
                || chosen.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            {
                let mut guard = shared.write();
                match write_res {
                    Ok(()) => {
                        if let Some(io) = guard.import_export.as_mut() {
                            io.error = None;
                        }
                        guard.last_status = Some(pawsh_core::global_i18n().fmt(
                            i18n::SnippetsKey::status_exported(snippet_count, &file_label),
                        ));
                    }
                    Err(err) => {
                        if let Some(io) = guard.import_export.as_mut() {
                            io.error = Some(err.to_string());
                        }
                        guard.last_status = Some(err.to_string());
                    }
                }
            }
            let _ = win_handle.update(cx, |_, window, _| {
                window.activate_window();
                window.refresh();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_import_picker(&self, window: &mut Window, cx: &mut App) {
        let prompt_title = SharedString::from(
            pawsh_core::global_i18n()
                .msg(i18n::SnippetsKey::IoActionChooseImport)
                .into_owned(),
        );
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(prompt_title),
        });
        let shared = Arc::clone(&self.shared);
        let win_handle = window.window_handle();

        cx.spawn(async move |cx| {
            let path = match rx.await {
                Ok(Ok(Some(paths))) => match paths.into_iter().next() {
                    Some(p) => p,
                    None => return,
                },
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(err)) => {
                    let err_text = err.to_string();
                    let msg = pawsh_core::global_i18n()
                        .fmt(i18n::SnippetsKey::err_open_file_picker(err_text.as_str()));
                    if let Some(io) = shared.write().import_export.as_mut() {
                        io.error = Some(msg);
                    }
                    let _ = win_handle.update(cx, |_, window, _| window.refresh());
                    return;
                }
            };

            let read_path = path.clone();
            let parsed_res = cx
                .background_executor()
                .spawn(async move {
                    let bytes = read_bounded_file(&read_path)?;
                    let hint = SnippetFileFormat::from_path(&read_path);
                    parse_import_bytes(&bytes, hint)
                })
                .await;

            let label = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            {
                let mut guard = shared.write();
                match parsed_res {
                    Ok((fmt, bundle)) => {
                        let preview = preview_import(&guard.config, bundle, label, fmt);
                        let io = guard
                            .import_export
                            .get_or_insert_with(ImportExportModalState::default);
                        io.tab = ImportExportTab::Import;
                        io.preview = Some(preview);
                        io.error = None;
                    }
                    Err(err) => {
                        let io = guard
                            .import_export
                            .get_or_insert_with(ImportExportModalState::default);
                        io.tab = ImportExportTab::Import;
                        io.preview = None;
                        io.error = Some(err.to_string());
                    }
                }
            }
            let _ = win_handle.update(cx, |_, window, _| {
                window.activate_window();
                window.refresh();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_export_group_report(
        &self,
        as_json: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(tracker) = self.shared.active_group_run() else {
            return;
        };
        let snap = tracker.snapshot();
        let content_res = if as_json {
            format_run_report_json(&snap)
        } else {
            Ok(format_run_report_markdown(&snap))
        };
        let content = match content_res {
            Ok(c) => c,
            Err(err) => {
                self.shared.write().group_summary.export_error = Some(err);
                return;
            }
        };
        let dir = dirs::document_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(std::env::temp_dir);
        let suggested = if as_json {
            "pawsh-host-group-report.json"
        } else {
            "pawsh-host-group-report.md"
        };
        let rx = cx.prompt_for_new_path(&dir, Some(suggested));
        let shared = Arc::clone(&self.shared);
        let win_handle = window.window_handle();

        cx.spawn(async move |cx| {
            let chosen = match rx.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(err)) => {
                    let err_text = err.to_string();
                    shared.write().group_summary.export_error = Some(
                        pawsh_core::global_i18n()
                            .fmt(i18n::SnippetsKey::err_open_save_dialog(err_text.as_str())),
                    );
                    let _ = win_handle.update(cx, |_, window, _| window.refresh());
                    return;
                }
            };
            let write_path = chosen.clone();
            let res = cx
                .background_executor()
                .spawn(async move { write_export_file(&write_path, &content) })
                .await;
            {
                let mut guard = shared.write();
                match res {
                    Ok(()) => {
                        guard.group_summary.export_error = None;
                        let name = chosen.file_name().map_or_else(
                            || chosen.display().to_string(),
                            |n| n.to_string_lossy().into_owned(),
                        );
                        guard.last_status = Some(
                            pawsh_core::global_i18n()
                                .fmt(i18n::SnippetsKey::group_status_saved_report(&name)),
                        );
                    }
                    Err(err) => {
                        guard.group_summary.export_error = Some(err.to_string());
                    }
                }
            }
            let _ = win_handle.update(cx, |_, window, _| {
                window.activate_window();
                window.refresh();
            });
        })
        .detach();
    }

    pub(crate) fn handle_confirm_host_group_run(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        let validated = {
            let mut guard = self.shared.write();
            let Some(confirm) = guard.group_confirm.as_mut() else {
                return vec![HostAction::CloseOverlay];
            };
            let members = confirm.selected_group().map_or_default(|g| g.hosts.clone());
            let group_name = confirm
                .selected_group()
                .map_or_default(|g| g.group_name.clone());
            match validate_preflight_confirmation(
                &confirm.rendered_command,
                &members,
                &confirm.assessment,
                confirm.checkbox_confirmed,
                confirm.typed_confirm.text(),
            ) {
                Ok(()) => Ok(HostGroupExecutionPlan {
                    snippet_id: confirm.snippet_id.clone(),
                    snippet_title: confirm.snippet_title.clone(),
                    group_name,
                    rendered_command: confirm.rendered_command.clone(),
                    members,
                    max_concurrency: confirm.max_concurrency,
                    per_host_timeout: Duration::from_secs(confirm.timeout_secs),
                    redact_output: confirm.redact_output,
                }),
                Err(err) => {
                    confirm.validation_error = Some(err.to_string());
                    Err(())
                }
            }
        };

        match validated {
            Ok(plan) => self.start_group_run(plan, window, cx),
            Err(()) => vec![HostAction::NotifyPluginUi],
        }
    }
}
