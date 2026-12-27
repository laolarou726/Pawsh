//! Workbench orchestration for:
//! - Non-fatal Unknown-Keys / Future-Config-Version warning banner (`P6.4`)
//! - Preferences → About / Advanced Export Settings (`.zip`), Validated Import with Preview Diff
//!   Modal, and Reset All Settings with Automatic Timestamped Backup (`P6.4`).
//!
//! All archive compression, extraction, TOML validation, backup writes, and OS editor launches
//! execute off the GPUI UI thread via Tokio `spawn_blocking` / GPUI `background_executor` and
//! native async file pickers (`cx.prompt_for_new_path` / `cx.prompt_for_paths`).

use super::PawshWorkbench;
use super::a11y::{
    self, A11Y_NODE_SETTINGS_IMPORT_APPLY, A11Y_NODE_SETTINGS_IMPORT_CANCEL,
    A11Y_NODE_SETTINGS_IMPORT_DIALOG, A11Y_NODE_SETTINGS_RESET_CANCEL,
    A11Y_NODE_SETTINGS_RESET_CONFIRM, A11Y_NODE_SETTINGS_RESET_DIALOG, FOCUS_SCOPE_SETTINGS_IMPORT,
    FOCUS_SCOPE_SETTINGS_RESET, UnknownKeysA11yLabels,
};
use super::config_recovery_banner::open_config_file_in_os_editor;
use super::unknown_keys_banner::{
    UnknownKeysBannerAction, UnknownKeysBannerCallback, format_unknown_keys_detail,
};
use crate::core_settings::{
    CoreSettingsBundleAction, CoreSettingsBundleCallback, SettingsBundleStatusBanner,
};
use crate::i18n::{AppSettingsKey, WorkbenchKey};
use gpui_kit::{Context, KeyDownEvent, PathPromptOptions, Window};
use pawsh_components::Tone;
use pawsh_config::{
    ConfigWatchEvent, apply_settings_bundle_import, export_settings_bundle,
    inspect_settings_bundle, reset_all_settings_with_backup, suggested_export_filename,
};
use pawsh_core::{CoreKey, NoticeLevel, PluginId, SessionId, SessionNotice};
use pawsh_plugin_api::HostEvent;
use pawsh_ui::I18nUiExt;
use pawsh_ui::a11y::FocusKeyEvent;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

impl PawshWorkbench {
    /// Returns `true` when the non-fatal unknown-keys / future-version warning banner should be
    /// visible (hidden while fatal recovery mode is active or when dismissed for the current
    /// warning signature).
    #[must_use]
    pub(crate) fn should_show_unknown_keys_banner(&self) -> bool {
        if self.chrome.config_recovery.is_some() {
            return false;
        }
        let Some(sig) = self.chrome.config_load_report.warning_signature() else {
            return false;
        };
        self.chrome.unknown_keys_dismissed_sig.as_deref() != Some(sig.as_str())
    }

    /// Refreshes `self.chrome.config_load_report` from `ConfigStore`, clearing any prior dismissal once
    /// warnings resolve (or when a different set of unknown keys appears on hot-reload).
    pub(crate) fn refresh_config_load_report(&mut self) {
        let next = self.state.config_store.last_load_report();
        let next_sig = next.warning_signature();
        if next_sig.is_none() || self.chrome.unknown_keys_dismissed_sig != next_sig {
            self.chrome.unknown_keys_dismissed_sig = None;
        }
        self.chrome.config_load_report = next;
        self.sync_unknown_keys_a11y();
    }

    /// Synchronizes the unknown-keys warning banner's accessibility subtree (`A11yRole::Alert`).
    pub(crate) fn sync_unknown_keys_a11y(&mut self) {
        if !self.should_show_unknown_keys_banner() {
            a11y::sync_unknown_keys_a11y(&mut self.overlays.a11y, None);
            return;
        }
        let i18n = self.i18n_snapshot();
        let detail = format_unknown_keys_detail(&self.chrome.config_load_report, &i18n);
        let banner_label = i18n.fmt(WorkbenchKey::config_unknown_keys_banner_a11y(
            detail.as_str(),
        ));
        let open_label = i18n.msg(WorkbenchKey::ConfigUnknownKeysOpenConfig);
        let dismiss_label = i18n.msg(WorkbenchKey::ConfigUnknownKeysDismiss);
        a11y::sync_unknown_keys_a11y(
            &mut self.overlays.a11y,
            Some(UnknownKeysA11yLabels {
                banner: banner_label.as_str(),
                open_config: open_label.as_ref(),
                dismiss: dismiss_label.as_ref(),
            }),
        );
    }

    /// Politely announces active unknown-key warnings to assistive technology.
    pub(crate) fn announce_unknown_keys_warning(&mut self) {
        if !self.should_show_unknown_keys_banner() {
            return;
        }
        let i18n = self.i18n_snapshot();
        let detail = format_unknown_keys_detail(&self.chrome.config_load_report, &i18n);
        let msg = i18n.fmt(WorkbenchKey::config_unknown_keys_banner_a11y(
            detail.as_str(),
        ));
        a11y::announce_unknown_keys(&self.overlays.a11y, msg.as_str());
    }

    /// Handles **Open `config.toml`** and **Dismiss** actions from the unknown-keys warning banner.
    pub(crate) fn handle_unknown_keys_banner_action(
        &mut self,
        action: UnknownKeysBannerAction,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            UnknownKeysBannerAction::OpenConfig => {
                let target_path = self.state.config_store.config_path();
                cx.spawn(async move |this, cx| {
                    let open_res = cx
                        .background_executor()
                        .spawn(async move { open_config_file_in_os_editor(&target_path) })
                        .await;
                    if let Err(err_msg) = open_res
                        && let Err(update_err) = this.update(cx, |wb, cx| {
                            tracing::warn!(
                                error = %err_msg,
                                "failed to open config.toml from unknown-keys banner"
                            );
                            let i18n = wb.i18n_snapshot();
                            let msg = i18n
                                .fmt(WorkbenchKey::config_recovery_open_failed(err_msg.as_str()));
                            wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                        })
                    {
                        tracing::debug!(
                            error = %update_err,
                            "workbench dropped before reporting open-config error"
                        );
                    }
                })
                .detach();
            }
            UnknownKeysBannerAction::Dismiss => {
                self.chrome.unknown_keys_dismissed_sig =
                    self.chrome.config_load_report.warning_signature();
                self.sync_unknown_keys_a11y();
                cx.notify();
            }
        }
    }

    pub(super) fn make_unknown_keys_banner_callback(
        cx: &mut Context<Self>,
    ) -> UnknownKeysBannerCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, app| {
            let weak = weak.clone();
            window.defer(app, move |window, app| {
                if let Err(err) = weak.update(app, |wb, cx| {
                    wb.handle_unknown_keys_banner_action(action, window, cx);
                }) {
                    tracing::debug!(
                        error = %err,
                        "workbench dropped before unknown-keys banner callback ran"
                    );
                }
            });
        })
    }

    pub(super) fn make_settings_bundle_callback(
        cx: &mut Context<Self>,
    ) -> CoreSettingsBundleCallback {
        let weak = cx.weak_entity();
        Rc::new(move |action, window, app| {
            let weak = weak.clone();
            window.defer(app, move |window, app| {
                if let Err(err) = weak.update(app, |wb, cx| {
                    wb.handle_settings_bundle_action(action, window, cx);
                }) {
                    tracing::debug!(
                        error = %err,
                        "workbench dropped before settings bundle callback ran"
                    );
                }
            });
        })
    }

    /// Handles Preferences → About / Backup & Reset actions (`Export`, `Import`, `ConfirmImport`,
    /// `CancelImport`, `RequestResetAll`, `ConfirmResetAll`, `CancelResetAll`).
    pub(crate) fn handle_settings_bundle_action(
        &mut self,
        action: CoreSettingsBundleAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            CoreSettingsBundleAction::ExportSettings => {
                if self.overlays.settings_bundle_ui.busy {
                    return;
                }
                let default_dir = default_settings_picker_dir();
                let suggested = suggested_export_filename(SystemTime::now());
                let rx = cx.prompt_for_new_path(&default_dir, Some(suggested.as_str()));
                let store = self.state.config_store.clone();

                self.overlays.settings_bundle_ui.busy = true;
                cx.notify();

                self.services.settings_bundle_task = Some(cx.spawn(async move |this, cx| {
                    let dest_path = match rx.await {
                        Ok(Ok(Some(path))) => path,
                        Ok(Ok(None)) | Err(_) => {
                            let _ = this.update(cx, |wb, cx| {
                                wb.overlays.settings_bundle_ui.busy = false;
                                cx.notify();
                            });
                            return;
                        }
                        Ok(Err(picker_err)) => {
                            tracing::error!(
                                error = %picker_err,
                                "settings bundle export save picker failed"
                            );
                            let err_text = picker_err.to_string();
                            let _ = this.update(cx, |wb, cx| {
                                wb.overlays.settings_bundle_ui.busy = false;
                                let i18n = wb.i18n_snapshot();
                                let msg = i18n.fmt(WorkbenchKey::settings_bundle_export_failed(
                                    err_text.as_str(),
                                ));
                                wb.overlays.settings_bundle_ui.status_banner =
                                    Some(SettingsBundleStatusBanner {
                                        tone: Tone::Danger,
                                        message: msg.clone(),
                                    });
                                a11y::announce_config_recovery(
                                    &wb.overlays.a11y,
                                    msg.as_str(),
                                    true,
                                );
                                wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                                cx.notify();
                            });
                            return;
                        }
                    };

                    let res = cx
                        .background_executor()
                        .spawn(async move { export_settings_bundle(&store, &dest_path) })
                        .await;

                    let _ = this.update(cx, |wb, cx| {
                        wb.overlays.settings_bundle_ui.busy = false;
                        let i18n = wb.i18n_snapshot();
                        match res {
                            Ok(summary) => {
                                let display_path = summary.output_path.display().to_string();
                                let msg = if summary.redacted_secret_count > 0 {
                                    i18n.fmt(WorkbenchKey::settings_bundle_export_success_redacted(
                                        display_path.as_str(),
                                        summary.redacted_secret_count,
                                    ))
                                } else {
                                    i18n.fmt(WorkbenchKey::settings_bundle_export_success(
                                        display_path.as_str(),
                                    ))
                                };
                                wb.overlays.settings_bundle_ui.status_banner =
                                    Some(SettingsBundleStatusBanner {
                                        tone: Tone::Success,
                                        message: msg.clone(),
                                    });
                                a11y::announce_unknown_keys(&wb.overlays.a11y, msg.as_str());
                                wb.show_config_notice(NoticeLevel::Success, msg, 5500, cx);
                            }
                            Err(err) => {
                                tracing::error!(%err, "settings bundle export failed");
                                let err_text = err.to_string();
                                let msg = i18n.fmt(WorkbenchKey::settings_bundle_export_failed(
                                    err_text.as_str(),
                                ));
                                wb.overlays.settings_bundle_ui.status_banner =
                                    Some(SettingsBundleStatusBanner {
                                        tone: Tone::Danger,
                                        message: msg.clone(),
                                    });
                                a11y::announce_config_recovery(
                                    &wb.overlays.a11y,
                                    msg.as_str(),
                                    true,
                                );
                                wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                            }
                        }
                        cx.notify();
                    });
                }));
            }
            CoreSettingsBundleAction::ImportSettings => {
                if self.overlays.settings_bundle_ui.busy {
                    return;
                }
                let i18n = self.i18n_snapshot();
                let prompt = i18n.msg_shared(WorkbenchKey::SettingsBundleImportPickerPrompt);
                let rx = cx.prompt_for_paths(PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: false,
                    prompt: Some(prompt),
                });
                let store = self.state.config_store.clone();
                let win_handle = window.window_handle();

                self.overlays.settings_bundle_ui.busy = true;
                cx.notify();

                self.services.settings_bundle_task = Some(cx.spawn(async move |this, cx| {
                    let zip_path = match rx.await {
                        Ok(Ok(Some(paths))) => {
                            if let Some(path) = paths.into_iter().next() {
                                path
                            } else {
                                let _ = this.update(cx, |wb, cx| {
                                    wb.overlays.settings_bundle_ui.busy = false;
                                    cx.notify();
                                });
                                return;
                            }
                        }
                        Ok(Ok(None)) | Err(_) => {
                            let _ = this.update(cx, |wb, cx| {
                                wb.overlays.settings_bundle_ui.busy = false;
                                cx.notify();
                            });
                            return;
                        }
                        Ok(Err(picker_err)) => {
                            tracing::error!(
                                error = %picker_err,
                                "settings bundle import file picker failed"
                            );
                            let err_text = picker_err.to_string();
                            let _ = this.update(cx, |wb, cx| {
                                wb.overlays.settings_bundle_ui.busy = false;
                                let i18n = wb.i18n_snapshot();
                                let msg =
                                    i18n.fmt(WorkbenchKey::settings_bundle_import_inspect_failed(
                                        err_text.as_str(),
                                    ));
                                wb.overlays.settings_bundle_ui.status_banner =
                                    Some(SettingsBundleStatusBanner {
                                        tone: Tone::Danger,
                                        message: msg.clone(),
                                    });
                                a11y::announce_config_recovery(
                                    &wb.overlays.a11y,
                                    msg.as_str(),
                                    true,
                                );
                                wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                                cx.notify();
                            });
                            return;
                        }
                    };

                    let inspect_res = cx
                        .background_executor()
                        .spawn(async move { inspect_settings_bundle(&store, &zip_path) })
                        .await;

                    if let Err(win_err) = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.overlays.settings_bundle_ui.busy = false;
                            match inspect_res {
                                Ok(preview) => {
                                    window.activate_window();
                                    wb.open_settings_import_preview(preview, window, cx);
                                }
                                Err(err) => {
                                    tracing::warn!(
                                        %err,
                                        "settings bundle import validation failed"
                                    );
                                    let i18n = wb.i18n_snapshot();
                                    let err_text = err.to_string();
                                    let msg = i18n.fmt(
                                        WorkbenchKey::settings_bundle_import_inspect_failed(
                                            err_text.as_str(),
                                        ),
                                    );
                                    wb.overlays.settings_bundle_ui.status_banner =
                                        Some(SettingsBundleStatusBanner {
                                            tone: Tone::Danger,
                                            message: msg.clone(),
                                        });
                                    a11y::announce_config_recovery(
                                        &wb.overlays.a11y,
                                        msg.as_str(),
                                        true,
                                    );
                                    wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                                }
                            }
                            cx.notify();
                        });
                    }) {
                        tracing::debug!(
                            error = %win_err,
                            "window closed before opening settings bundle import preview"
                        );
                    }
                }));
            }
            CoreSettingsBundleAction::CancelImport => {
                if !self.overlays.settings_bundle_ui.busy {
                    self.close_settings_import_preview(cx);
                }
            }
            CoreSettingsBundleAction::ConfirmImport => {
                if self.overlays.settings_bundle_ui.busy {
                    return;
                }
                let Some(preview) = self.overlays.settings_bundle_ui.import_preview.clone() else {
                    return;
                };
                self.overlays.settings_bundle_ui.busy = true;
                cx.notify();

                let store = self.state.config_store.clone();
                let win_handle = window.window_handle();

                self.services.settings_bundle_task = Some(cx.spawn(async move |this, cx| {
                    let apply_res = cx
                        .background_executor()
                        .spawn(async move {
                            let res = apply_settings_bundle_import(&store, &preview)?;
                            let reloaded_launch = res
                                .launch_configs_updated
                                .then(|| store.load_launch_configs_or_default());
                            Ok::<_, pawsh_config::BundleError>((res, reloaded_launch))
                        })
                        .await;

                    if let Err(win_err) = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.overlays.settings_bundle_ui.busy = false;
                            match apply_res {
                                Ok((result, reloaded_launch)) => {
                                    wb.close_settings_import_preview(cx);
                                    wb.chrome.config_recovery =
                                        wb.state.config_store.recovery_state();
                                    let rev =
                                        wb.services.last_seen_config_watch_rev.saturating_add(1);
                                    wb.apply_reloaded_config(&result.config, rev, window, cx);
                                    wb.sync_config_recovery_a11y();
                                    wb.refresh_config_load_report();
                                    if wb.should_show_unknown_keys_banner() {
                                        wb.announce_unknown_keys_warning();
                                    }
                                    wb.publish_config_watch_event_to_siblings(
                                        ConfigWatchEvent::ConfigReloaded(result.config),
                                        cx,
                                    );
                                    if result.themes_updated {
                                        wb.reload_imported_themes(window, cx);
                                    }
                                    if let Some(launch_file) = reloaded_launch {
                                        let mut guard = wb.services.launch_configs_state.write();
                                        guard.user_file = launch_file;
                                        guard.revision = guard.revision.saturating_add(1);
                                    }
                                    let i18n = wb.i18n_snapshot();
                                    let backup_label = short_backup_label(&result.backup_path);
                                    let msg =
                                        i18n.fmt(WorkbenchKey::settings_bundle_import_success(
                                            result.applied_files.len(),
                                            backup_label.as_str(),
                                        ));
                                    wb.overlays.settings_bundle_ui.status_banner =
                                        Some(SettingsBundleStatusBanner {
                                            tone: Tone::Success,
                                            message: msg.clone(),
                                        });
                                    a11y::announce_unknown_keys(&wb.overlays.a11y, msg.as_str());
                                    wb.show_config_notice(NoticeLevel::Success, msg, 6000, cx);
                                }
                                Err(err) => {
                                    tracing::error!(%err, "failed to apply settings bundle import");
                                    let i18n = wb.i18n_snapshot();
                                    let err_text = err.to_string();
                                    let msg =
                                        i18n.fmt(WorkbenchKey::settings_bundle_import_failed(
                                            err_text.as_str(),
                                        ));
                                    wb.overlays.settings_bundle_ui.status_banner =
                                        Some(SettingsBundleStatusBanner {
                                            tone: Tone::Danger,
                                            message: msg.clone(),
                                        });
                                    a11y::announce_config_recovery(
                                        &wb.overlays.a11y,
                                        msg.as_str(),
                                        true,
                                    );
                                    wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                                }
                            }
                            cx.notify();
                        });
                    }) {
                        tracing::debug!(
                            error = %win_err,
                            "window closed before applying settings bundle import result"
                        );
                    }
                }));
            }
            CoreSettingsBundleAction::RequestResetAll => {
                if self.overlays.settings_bundle_ui.busy
                    || self.overlays.settings_bundle_ui.reset_confirm_open
                {
                    return;
                }
                self.overlays.settings_bundle_ui.reset_confirm_open = true;
                let i18n = self.i18n_snapshot();
                let title = i18n.msg(AppSettingsKey::AboutSettingsBundleResetModalTitle);
                let cancel = i18n.msg(CoreKey::ActionCancel);
                let confirm = i18n.msg(AppSettingsKey::AboutSettingsBundleResetModalConfirm);
                a11y::push_settings_reset_modal_scope(
                    &mut self.overlays.a11y,
                    title.as_ref(),
                    cancel.as_ref(),
                    confirm.as_ref(),
                );
                self.sync_pane_scroll_suppression(cx);
                self.ensure_workbench_focus(window, cx);
                cx.notify();
            }
            CoreSettingsBundleAction::CancelResetAll => {
                if !self.overlays.settings_bundle_ui.busy {
                    self.close_settings_reset_confirm(cx);
                }
            }
            CoreSettingsBundleAction::ConfirmResetAll => {
                if self.overlays.settings_bundle_ui.busy {
                    return;
                }
                self.overlays.settings_bundle_ui.busy = true;
                cx.notify();

                let store = self.state.config_store.clone();
                let win_handle = window.window_handle();

                self.services.settings_bundle_task = Some(cx.spawn(async move |this, cx| {
                    let reset_res = cx
                        .background_executor()
                        .spawn(async move { reset_all_settings_with_backup(&store) })
                        .await;

                    if let Err(win_err) = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |wb, cx| {
                            wb.overlays.settings_bundle_ui.busy = false;
                            match reset_res {
                                Ok(result) => {
                                    wb.close_settings_reset_confirm(cx);
                                    wb.chrome.config_recovery =
                                        wb.state.config_store.recovery_state();
                                    let rev =
                                        wb.services.last_seen_config_watch_rev.saturating_add(1);
                                    wb.apply_reloaded_config(&result.config, rev, window, cx);
                                    wb.sync_config_recovery_a11y();
                                    wb.refresh_config_load_report();
                                    if wb.should_show_unknown_keys_banner() {
                                        wb.announce_unknown_keys_warning();
                                    }
                                    wb.publish_config_watch_event_to_siblings(
                                        ConfigWatchEvent::ConfigReloaded(result.config),
                                        cx,
                                    );
                                    let i18n = wb.i18n_snapshot();
                                    let msg = if let Some(ref backup_path) = result.backup_path {
                                        let display = backup_path.display().to_string();
                                        i18n.fmt(
                                            WorkbenchKey::settings_bundle_reset_success_with_backup(
                                                display.as_str(),
                                            ),
                                        )
                                    } else {
                                        i18n.msg(WorkbenchKey::SettingsBundleResetSuccess)
                                            .into_owned()
                                    };
                                    wb.overlays.settings_bundle_ui.status_banner =
                                        Some(SettingsBundleStatusBanner {
                                            tone: Tone::Success,
                                            message: msg.clone(),
                                        });
                                    a11y::announce_unknown_keys(&wb.overlays.a11y, msg.as_str());
                                    wb.show_config_notice(NoticeLevel::Success, msg, 6500, cx);
                                }
                                Err(err) => {
                                    tracing::error!(%err, "failed to reset all settings");
                                    let i18n = wb.i18n_snapshot();
                                    let err_text = err.to_string();
                                    let msg = i18n.fmt(WorkbenchKey::settings_bundle_reset_failed(
                                        err_text.as_str(),
                                    ));
                                    wb.overlays.settings_bundle_ui.status_banner =
                                        Some(SettingsBundleStatusBanner {
                                            tone: Tone::Danger,
                                            message: msg.clone(),
                                        });
                                    a11y::announce_config_recovery(
                                        &wb.overlays.a11y,
                                        msg.as_str(),
                                        true,
                                    );
                                    wb.show_config_notice(NoticeLevel::Error, msg, 6500, cx);
                                }
                            }
                            cx.notify();
                        });
                    }) {
                        tracing::debug!(
                            error = %win_err,
                            "window closed before applying reset-all-settings result"
                        );
                    }
                }));
            }
        }
    }

    pub(crate) fn open_settings_import_preview(
        &mut self,
        preview: pawsh_config::ImportBundlePreview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let already_open = self.overlays.settings_bundle_ui.import_preview.is_some();
        self.overlays.settings_bundle_ui.import_preview = Some(preview);
        if !already_open {
            let i18n = self.i18n_snapshot();
            let title = i18n.msg(AppSettingsKey::AboutSettingsBundleImportModalTitle);
            let cancel = i18n.msg(CoreKey::ActionCancel);
            let apply = i18n.msg(AppSettingsKey::AboutSettingsBundleImportModalApply);
            a11y::push_settings_import_modal_scope(
                &mut self.overlays.a11y,
                title.as_ref(),
                cancel.as_ref(),
                apply.as_ref(),
            );
        }
        self.sync_pane_scroll_suppression(cx);
        self.ensure_workbench_focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_settings_import_preview(&mut self, cx: &mut Context<Self>) {
        if self
            .overlays
            .settings_bundle_ui
            .import_preview
            .take()
            .is_none()
        {
            return;
        }
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            FOCUS_SCOPE_SETTINGS_IMPORT,
            A11Y_NODE_SETTINGS_IMPORT_DIALOG,
        );
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    pub(crate) fn close_settings_reset_confirm(&mut self, cx: &mut Context<Self>) {
        if !self.overlays.settings_bundle_ui.reset_confirm_open {
            return;
        }
        self.overlays.settings_bundle_ui.reset_confirm_open = false;
        a11y::pop_modal_scope_with_nodes(
            &mut self.overlays.a11y,
            FOCUS_SCOPE_SETTINGS_RESET,
            A11Y_NODE_SETTINGS_RESET_DIALOG,
        );
        self.sync_pane_scroll_suppression(cx);
        cx.notify();
    }

    pub(super) fn handle_settings_import_modal_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.handle_settings_bundle_action(CoreSettingsBundleAction::CancelImport, window, cx);
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift)) && no_cmd_mods {
            match self.overlays.a11y.focus_manager().focused() {
                Some(A11Y_NODE_SETTINGS_IMPORT_CANCEL) => {
                    self.handle_settings_bundle_action(
                        CoreSettingsBundleAction::CancelImport,
                        window,
                        cx,
                    );
                }
                Some(A11Y_NODE_SETTINGS_IMPORT_APPLY) => {
                    self.handle_settings_bundle_action(
                        CoreSettingsBundleAction::ConfirmImport,
                        window,
                        cx,
                    );
                }
                _ => {}
            }
        }
        cx.stop_propagation();
    }

    pub(super) fn handle_settings_reset_modal_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let no_cmd_mods = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        if ks.key == "escape" && no_cmd_mods {
            self.handle_settings_bundle_action(
                CoreSettingsBundleAction::CancelResetAll,
                window,
                cx,
            );
            cx.stop_propagation();
            return;
        }
        if ks.key == "tab" && no_cmd_mods {
            let _ = self.overlays.a11y.handle_focus_key(FocusKeyEvent::Tab {
                shift: ks.modifiers.shift,
            });
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if (ks.key == "enter" || (ks.key == "space" && !ks.modifiers.shift)) && no_cmd_mods {
            match self.overlays.a11y.focus_manager().focused() {
                Some(A11Y_NODE_SETTINGS_RESET_CANCEL) => {
                    self.handle_settings_bundle_action(
                        CoreSettingsBundleAction::CancelResetAll,
                        window,
                        cx,
                    );
                }
                Some(A11Y_NODE_SETTINGS_RESET_CONFIRM) => {
                    self.handle_settings_bundle_action(
                        CoreSettingsBundleAction::ConfirmResetAll,
                        window,
                        cx,
                    );
                }
                _ => {}
            }
        }
        cx.stop_propagation();
    }

    fn reload_imported_themes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let empty = toml::Value::Table(toml::Table::new());
        let theme_cfg = self
            .state
            .config
            .plugins
            .raw_settings("pawsh.themes")
            .unwrap_or(&empty)
            .clone();
        self.services
            .plugin_host
            .notify_config_changed(&PluginId::from("pawsh.themes"), &theme_cfg);
        let mut follow = VecDeque::new();
        self.broadcast_host_event(
            &HostEvent::ThemesChangedExternally {
                paths: vec![self.state.config_store.themes_dir()],
            },
            &mut follow,
            window,
            cx,
        );
        self.refresh_appearance(window, cx);
        if !follow.is_empty() {
            self.dispatch_host_actions(follow.into(), window, cx);
        }
    }

    fn show_config_notice(
        &mut self,
        level: NoticeLevel,
        message: String,
        transient_ms: u32,
        cx: &mut Context<Self>,
    ) {
        let sid = self
            .state
            .active_pane_and_session()
            .map_or_else(SessionId::new, |(_, sid)| sid);
        self.show_session_notice(
            sid,
            SessionNotice {
                level,
                message,
                transient_ms,
            },
            cx,
        );
    }
}

fn default_settings_picker_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

fn short_backup_label(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .map_or_else(|| path.display().to_string(), str::to_string)
}
