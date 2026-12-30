//! GPUI 0.3 [`UiPlugin`] companion implementation for `pawsh.notifications`:
//! OS notification dispatch/dismissal, zero-idle-wakeup silence monitor task, tab/status
//! indicators, in-app alert toast overlays, keyboard/secret form handling, and Settings UI.

use crate::alerts::{ActiveAlertToast, AlertToastTone, SilenceMonitorDirective};
use crate::chrome;
use crate::credentials::PushSecretSlot;
use crate::i18n;
use crate::push::{PushChannelKind, PushEventKind, PushMessage};
use crate::push_settings::NotificationFormInputs;
use crate::runtime::NotificationsRuntime;
use crate::settings_tab;
use crate::state::{
    ChannelDeliveryStatus, CommandFinishedInput, HistoryRecordInput, MAX_OSC_COOLDOWN_MS,
    NotificationHistoryEntry, NotificationHistoryKind, NotificationInputField, NotificationPayload,
    NotificationsConfig, NotificationsMessage, PushFeedbackBanner, SessionBinding,
    TerminalNotificationInput, build_test_notification, evaluate_bell, evaluate_command_finished,
    evaluate_terminal_notification, parse_ignored_commands_csv,
};
use crate::{
    ACTIONS, CAPABILITIES, CMD_OPEN_SETTINGS, CMD_TEST, CMD_TOGGLE, CMD_TOGGLE_ACTIVITY,
    CMD_TOGGLE_SILENCE, PLUGIN_ID, SUBSCRIBED_HOOKS, TAB_NOTIFICATIONS,
};
use gpui_kit::{AnyElement, App, Keystroke, SharedString, SystemNotification, Task, Window};
use pawsh_core::{PluginId, SessionId, global_i18n};
use pawsh_plugin_api::{
    CommandId, HookFlags, HostAction, HostEvent, NotificationUrgency, PluginCapabilities,
    SettingsSearchItem, SettingsTabDescriptor, StatusAlign,
};
use pawsh_ui::components::TextEditOutcome;
use pawsh_ui::{
    FormKeyDispatch, HostActionSink, IconName, PaneOverlayContext, TabSummary, UiPlugin,
    WorkspaceRenderView, is_escape_key,
};
use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;
use zeroize::Zeroizing;

/// GPUI 0.3 UI companion plugin dispatching native OS notifications, Silence/Activity Alerts,
/// tab/status indicators, in-app toasts, and rendering Preferences → Notifications.
pub struct NotificationsUiPlugin {
    pub(crate) runtime: Arc<NotificationsRuntime>,
    pub(crate) inputs: NotificationFormInputs,
    pub(crate) silence_task: Option<Task<()>>,
    pub(crate) ui_wakeup_task: Option<Task<()>>,
}

impl NotificationsUiPlugin {
    /// Returns a handle to the shared runtime (useful for headless GPUI layout & state tests).
    pub fn runtime(&self) -> &Arc<NotificationsRuntime> {
        &self.runtime
    }

    fn tab_is_interactive(view: &WorkspaceRenderView<'_>) -> bool {
        view.settings_open
            && view.active_settings_tab == Some(TAB_NOTIFICATIONS)
            && view.active_overlay.is_none()
            && view.active_popover.is_none()
    }

    fn focused_field_is_active(&self, view: &WorkspaceRenderView<'_>) -> bool {
        if !Self::tab_is_interactive(view) {
            return false;
        }
        let Some(field) = self.inputs.focused else {
            return false;
        };
        match view.active_settings_sub_section {
            Some(active_sub) => active_sub == field.settings_sub_section(),
            None => true,
        }
    }

    fn sync_inputs_from_config(&mut self) {
        let cfg = self.runtime.state.read().config.clone();
        self.inputs.sync_non_secret_from_config(&cfg);
    }

    fn commit_non_secret_field(&self, field: NotificationInputField) -> Vec<HostAction> {
        let text = self.inputs.field(field).text().to_string();
        let mut guard = self.runtime.state.write();
        match field {
            NotificationInputField::IgnoredCommands => {
                guard.config.ignored_commands = parse_ignored_commands_csv(&text);
            }
            NotificationInputField::NtfyServerUrl => {
                guard.config.push.ntfy.server_url = text.trim().to_string();
            }
            NotificationInputField::NtfyTopic => {
                guard.config.push.ntfy.topic = text.trim().to_string();
            }
            NotificationInputField::NtfyTags => {
                guard.config.push.ntfy.tags = text.trim().to_string();
            }
            NotificationInputField::WebhookUrl => {
                guard.config.push.webhook.url = text.trim().to_string();
            }
            NotificationInputField::WebhookAuthHeader => {
                guard.config.push.webhook.auth_header_name = text.trim().to_string();
            }
            NotificationInputField::TelegramChatId => {
                guard.config.push.telegram.chat_id = text.trim().to_string();
            }
            NotificationInputField::NtfyToken
            | NotificationInputField::WebhookAuthToken
            | NotificationInputField::SlackWebhookUrl
            | NotificationInputField::TelegramBotToken => {
                // Secrets are NEVER persisted into config.toml!
                return vec![HostAction::NotifyPluginUi];
            }
        }
        ACTIONS.save_config_and_notify(guard.config.to_toml())
    }

    fn dispatch_payload(payload: NotificationPayload, cx: &App) {
        cx.show_system_notification(SystemNotification {
            tag: SharedString::from(payload.tag),
            title: SharedString::from(payload.title),
            body: SharedString::from(payload.body),
            actions: Vec::new(),
        });
    }

    fn dismiss_tags(tags: Vec<String>, cx: &App) {
        for tag in tags {
            cx.dismiss_system_notification(&tag).detach();
        }
    }

    fn ensure_background_tasks(&mut self, window: &Window, cx: &App) {
        if cx.is_test() {
            return;
        }
        if self.silence_task.is_none() {
            let rt = Arc::clone(&self.runtime);
            let silence_notify = Arc::clone(&rt.silence_notify);
            let bg = cx.background_executor().clone();
            self.silence_task = Some(window.spawn(cx, async move |_cx| {
                loop {
                    let notified = silence_notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();

                    let directive = {
                        let guard = rt.state.read();
                        guard.alerts.compute_directive(guard.active, Instant::now())
                    };
                    match directive {
                        SilenceMonitorDirective::Stop => break,
                        SilenceMonitorDirective::Park => {
                            // Zero idle wakeups when no unfired silence watch is armed.
                            notified.await;
                            continue;
                        }
                        SilenceMonitorDirective::Sleep(delay) => {
                            tokio::select! {
                                biased;
                                () = notified => continue,
                                () = bg.timer(delay) => {}
                            }
                        }
                        SilenceMonitorDirective::FireNow => {}
                    }

                    let due = {
                        let mut guard = rt.state.write();
                        if !guard.active {
                            break;
                        }
                        guard.alerts.collect_due_silence_alerts(Instant::now())
                    };
                    for alert in due {
                        rt.deliver_fired_alert(alert);
                    }
                }
            }));
        }

        if self.ui_wakeup_task.is_none() {
            let rt = Arc::clone(&self.runtime);
            let ui_notify = Arc::clone(&rt.ui_notify);
            let bg = cx.background_executor().clone();
            self.ui_wakeup_task = Some(window.spawn(cx, async move |cx| {
                loop {
                    let notified = ui_notify.notified();
                    tokio::pin!(notified);
                    notified.as_mut().enable();

                    if !rt.state.read().active {
                        break;
                    }
                    if !rt.has_pending_ui_work() {
                        let now_ms = pawsh_core::time::unix_epoch_ms();
                        let toast_delay = rt.state.read().next_toast_expiry_delay(now_ms);
                        match toast_delay {
                            None => {
                                // Zero idle wakeups when no live toast or pending UI work exists.
                                notified.await;
                            }
                            Some(delay) => {
                                tokio::select! {
                                    biased;
                                    () = notified => {}
                                    () = bg.timer(delay) => {
                                        let expired_at = pawsh_core::time::unix_epoch_ms();
                                        let _ = rt.state.write().prune_expired_toasts(expired_at);
                                    }
                                }
                            }
                        }
                    }
                    if !rt.state.read().active {
                        break;
                    }
                    let pending = rt.drain_pending_os_notifications();
                    let now_ms = pawsh_core::time::unix_epoch_ms();
                    let _ = rt.state.write().prune_expired_toasts(now_ms);
                    let update_res = cx.update(|window, app| {
                        for payload in pending {
                            Self::dispatch_payload(payload, app);
                        }
                        window.refresh();
                    });
                    if update_res.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    fn send_test_notification(&self, cx: &App) -> Vec<HostAction> {
        let payload = build_test_notification();
        Self::dispatch_payload(payload.clone(), cx);
        let mut guard = self.runtime.state.write();
        guard.test_sent_feedback = true;
        guard.total_sent = guard.total_sent.saturating_add(1);
        guard.record_history_item(HistoryRecordInput {
            tag: payload.tag,
            kind: NotificationHistoryKind::Test,
            title: payload.title,
            body: payload.body,
            session_id: None,
            tab_id: None,
            pane_id: None,
            session_label: "Pawsh".to_string(),
        });
        vec![HostAction::NotifyPluginUi]
    }

    fn resolve_session_binding(&self, session_id: SessionId) -> Option<SessionBinding> {
        let existing = self.runtime.state.read().sessions.get(&session_id).cloned();
        if let Some(existing) = existing {
            return Some(existing);
        }
        let hub = self.runtime.hub.read().clone()?;
        hub.list_targets()
            .into_iter()
            .find(|t| t.session_id == session_id)
            .map(|t| SessionBinding {
                window_id: t.window_id.as_u64(),
                tab_id: t.tab_id,
                pane_id: t.pane_id,
                title: if t.tab_title.is_empty() {
                    t.label
                } else {
                    t.tab_title
                },
            })
    }

    fn resolve_current_session(&self, view: Option<&WorkspaceRenderView<'_>>) -> Option<SessionId> {
        if let Some(v) = view
            && let Some(active) = v.active_session
        {
            let mut guard = self.runtime.state.write();
            guard.active_session = Some(active.id);
            guard.active_tab = Some(v.active_tab);
            guard.active_pane = v.active_pane;
            guard.alerts.active_tab = Some(v.active_tab);
            guard.alerts.active_pane = v.active_pane;
            guard.alerts.update_session_meta(
                active.id,
                Some(v.window_id.as_u64()),
                Some(v.active_tab),
                v.active_pane,
                Some(&active.title),
            );
            return Some(active.id);
        }
        let (active_tab, tab_session, active_session) = {
            let guard = self.runtime.state.read();
            let tab_session = guard.active_tab.and_then(|tab| guard.session_for_tab(tab));
            (guard.active_tab, tab_session, guard.active_session)
        };
        if let Some(sid) = tab_session {
            return Some(sid);
        }
        if let Some(tab) = active_tab
            && let Some(hub) = self.runtime.hub.read().clone()
            && let Some(target) = hub.list_targets().into_iter().find(|t| t.tab_id == tab)
        {
            return Some(target.session_id);
        }
        if let Some(sid) = active_session {
            return Some(sid);
        }
        let hub = self.runtime.hub.read().clone()?;
        hub.list_targets().first().map(|t| t.session_id)
    }

    fn toggle_silence_for_session(&self, session_id: SessionId) -> Vec<HostAction> {
        let (armed, threshold_secs) = {
            let mut guard = self.runtime.state.write();
            let threshold = guard.config.alerts.silence_threshold_secs;
            let armed = guard
                .alerts
                .toggle_silence(session_id, threshold, Instant::now());
            let meta = guard.alerts.session_meta.get(&session_id).cloned();
            let now_ms = pawsh_core::time::unix_epoch_ms();
            if guard.config.alerts.show_in_app_toast {
                let i18n = global_i18n();
                let body = if armed {
                    i18n.fmt(i18n::NotificationsKey::toast_watch_armed_silence(threshold))
                } else {
                    i18n.msg(i18n::NotificationsKey::ToastWatchDisarmedSilence)
                        .into_owned()
                };
                guard.push_alert_toast(ActiveAlertToast {
                    id: 0,
                    title: i18n.msg(i18n::NotificationsKey::TabTitle).into_owned(),
                    body,
                    kind: if armed {
                        AlertToastTone::Accent
                    } else {
                        AlertToastTone::Success
                    },
                    tab_id: meta.as_ref().and_then(|m| m.tab_id),
                    pane_id: meta.as_ref().and_then(|m| m.pane_id),
                    created_at_ms: now_ms,
                    expires_at_ms: now_ms.saturating_add(3_500),
                });
            }
            (armed, threshold)
        };
        tracing::debug!(
            session_id = session_id.as_u64(),
            armed,
            threshold_secs,
            "toggled silence alert watch"
        );
        self.runtime.refresh_observer_interest();
        self.runtime.signal_silence_monitor();
        self.runtime.signal_ui_dirty();
        vec![HostAction::NotifyPluginUi]
    }

    fn toggle_activity_for_session(&self, session_id: SessionId) -> Vec<HostAction> {
        let armed = {
            let mut guard = self.runtime.state.write();
            let armed = guard.alerts.toggle_activity(session_id);
            let meta = guard.alerts.session_meta.get(&session_id).cloned();
            let now_ms = pawsh_core::time::unix_epoch_ms();
            if guard.config.alerts.show_in_app_toast {
                let i18n = global_i18n();
                let body = if armed {
                    i18n.msg(i18n::NotificationsKey::ToastWatchArmedActivity)
                        .into_owned()
                } else {
                    i18n.msg(i18n::NotificationsKey::ToastWatchDisarmedActivity)
                        .into_owned()
                };
                guard.push_alert_toast(ActiveAlertToast {
                    id: 0,
                    title: i18n.msg(i18n::NotificationsKey::TabTitle).into_owned(),
                    body,
                    kind: if armed {
                        AlertToastTone::Accent
                    } else {
                        AlertToastTone::Success
                    },
                    tab_id: meta.as_ref().and_then(|m| m.tab_id),
                    pane_id: meta.as_ref().and_then(|m| m.pane_id),
                    created_at_ms: now_ms,
                    expires_at_ms: now_ms.saturating_add(3_500),
                });
            }
            armed
        };
        tracing::debug!(
            session_id = session_id.as_u64(),
            armed,
            "toggled background activity alert watch"
        );
        self.runtime.refresh_observer_interest();
        self.runtime.signal_ui_dirty();
        vec![HostAction::NotifyPluginUi]
    }

    fn save_channel_secret_async(&mut self, slot: PushSecretSlot) -> Vec<HostAction> {
        let secret_val = {
            let edit = self.inputs.secret_field_mut(slot);
            let raw = Zeroizing::new(edit.text().trim().to_string());
            edit.zeroize_and_clear();
            raw
        };
        self.inputs.reveal_secret.insert(slot, false);
        let channel = slot_channel(slot);
        let rt = Arc::clone(&self.runtime);
        let Some(handle) = rt.resolve_tokio_handle() else {
            rt.state.write().push_banner = Some(PushFeedbackBanner {
                is_error: true,
                message: global_i18n().fmt(i18n::NotificationsKey::settings_push_secret_error(
                    "async runtime unavailable",
                )),
            });
            return vec![HostAction::NotifyPluginUi];
        };

        handle.spawn(async move {
            let deleting = secret_val.is_empty();
            let res = rt.dispatcher.vault().store_secret(slot, secret_val).await;
            let i18n = global_i18n();
            let mut guard = rt.state.write();
            if !guard.active {
                return;
            }
            match res {
                Ok(()) => {
                    guard.keychain_presence.set(slot, !deleting);
                    let msg = if deleting {
                        i18n.fmt(i18n::NotificationsKey::settings_push_secret_cleared(
                            channel.display_name(),
                        ))
                    } else {
                        i18n.fmt(i18n::NotificationsKey::settings_push_secret_saved(
                            channel.display_name(),
                        ))
                    };
                    guard.push_banner = Some(PushFeedbackBanner {
                        is_error: false,
                        message: msg,
                    });
                }
                Err(err) => {
                    let err_msg = i18n.fmt(i18n::NotificationsKey::settings_push_secret_error(
                        &err.to_string(),
                    ));
                    guard.push_banner = Some(PushFeedbackBanner {
                        is_error: true,
                        message: err_msg,
                    });
                }
            }
            drop(guard);
            rt.signal_ui_dirty();
        });
        vec![HostAction::NotifyPluginUi]
    }

    fn clear_channel_secret_async(&mut self, slot: PushSecretSlot) -> Vec<HostAction> {
        self.inputs.secret_field_mut(slot).zeroize_and_clear();
        self.inputs.reveal_secret.insert(slot, false);
        let channel = slot_channel(slot);
        let rt = Arc::clone(&self.runtime);
        let Some(handle) = rt.resolve_tokio_handle() else {
            rt.state.write().push_banner = Some(PushFeedbackBanner {
                is_error: true,
                message: global_i18n().fmt(i18n::NotificationsKey::settings_push_secret_error(
                    "async runtime unavailable",
                )),
            });
            return vec![HostAction::NotifyPluginUi];
        };

        handle.spawn(async move {
            let res = rt.dispatcher.vault().delete_secret(slot).await;
            let i18n = global_i18n();
            let mut guard = rt.state.write();
            if !guard.active {
                return;
            }
            match res {
                Ok(()) => {
                    guard.keychain_presence.set(slot, false);
                    guard.push_banner = Some(PushFeedbackBanner {
                        is_error: false,
                        message: i18n.fmt(i18n::NotificationsKey::settings_push_secret_cleared(
                            channel.display_name(),
                        )),
                    });
                }
                Err(err) => {
                    guard.push_banner = Some(PushFeedbackBanner {
                        is_error: true,
                        message: i18n.fmt(i18n::NotificationsKey::settings_push_secret_error(
                            &err.to_string(),
                        )),
                    });
                }
            }
            drop(guard);
            rt.signal_ui_dirty();
        });
        vec![HostAction::NotifyPluginUi]
    }

    fn send_channel_test_async(&self, channel: PushChannelKind) -> Vec<HostAction> {
        let push_cfg = {
            let mut guard = self.runtime.state.write();
            guard.push_testing.insert(channel, true);
            guard.push_banner = None;
            guard.config.push.clone()
        };
        let rt = Arc::clone(&self.runtime);
        let Some(handle) = rt.resolve_tokio_handle() else {
            let mut guard = rt.state.write();
            guard.push_testing.insert(channel, false);
            let msg = global_i18n().fmt(i18n::NotificationsKey::settings_push_test_err(
                channel.display_name(),
                "async runtime unavailable",
            ));
            guard.push_channel_status.insert(
                channel,
                ChannelDeliveryStatus {
                    is_error: true,
                    message: "async runtime unavailable".to_string(),
                },
            );
            guard.push_banner = Some(PushFeedbackBanner {
                is_error: true,
                message: msg,
            });
            return vec![HostAction::NotifyPluginUi];
        };

        handle.spawn(async move {
            let test_payload = build_test_notification();
            let msg = PushMessage::new(
                PushEventKind::Test,
                test_payload.title,
                test_payload.body,
                "Pawsh",
                false,
            );
            let res = rt
                .dispatcher
                .send_to_channel(&push_cfg, channel, &msg, true)
                .await;
            let i18n = global_i18n();
            let mut guard = rt.state.write();
            if !guard.active {
                return;
            }
            guard.push_testing.insert(channel, false);
            match res {
                Ok(receipt) => {
                    let banner_msg = i18n.fmt(i18n::NotificationsKey::settings_push_test_ok(
                        channel.display_name(),
                        receipt.status_code,
                    ));
                    guard.push_channel_status.insert(
                        channel,
                        ChannelDeliveryStatus {
                            is_error: false,
                            message: format!("HTTP {}", receipt.status_code),
                        },
                    );
                    guard.push_banner = Some(PushFeedbackBanner {
                        is_error: false,
                        message: banner_msg,
                    });
                }
                Err(err) => {
                    let err_detail = err.to_string();
                    let banner_msg = i18n.fmt(i18n::NotificationsKey::settings_push_test_err(
                        channel.display_name(),
                        &err_detail,
                    ));
                    guard.push_channel_status.insert(
                        channel,
                        ChannelDeliveryStatus {
                            is_error: true,
                            message: err_detail,
                        },
                    );
                    guard.push_banner = Some(PushFeedbackBanner {
                        is_error: true,
                        message: banner_msg,
                    });
                }
            }
            drop(guard);
            rt.signal_ui_dirty();
        });

        vec![HostAction::NotifyPluginUi]
    }

    /// Snapshot of the current in-app notification history list (newest first).
    pub fn history_snapshot(&self) -> Vec<NotificationHistoryEntry> {
        self.runtime.state.read().history.clone()
    }

    /// Pure message handler (non-test-notification messages can also be driven headlessly).
    pub fn process_message(
        &mut self,
        msg: &NotificationsMessage,
        cx: Option<&App>,
    ) -> Vec<HostAction> {
        match msg {
            NotificationsMessage::SetEnabled(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.enabled = *v;
                if !*v && self.inputs.focused == Some(NotificationInputField::IgnoredCommands) {
                    self.inputs.focused = None;
                }
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetFocusScope(scope) => {
                let mut guard = self.runtime.state.write();
                guard.config.focus_scope = *scope;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetStatusFilter(filter) => {
                let mut guard = self.runtime.state.write();
                guard.config.status_filter = *filter;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetMinDurationSecs(secs) => {
                let mut guard = self.runtime.state.write();
                guard.config.min_duration_secs = *secs;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetIncludeCommandText(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.include_command_text = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetIncludeExitCode(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.include_exit_code = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetNotifyOnBell(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.notify_on_bell = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetNotifyOnTerminalOsc(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.notify_on_terminal_osc = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetMinOscUrgency(urg) => {
                let mut guard = self.runtime.state.write();
                guard.config.min_osc_urgency = *urg;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetCriticalAlwaysNotify(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.critical_always_notify = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetOscCooldownMs(ms) => {
                let mut guard = self.runtime.state.write();
                guard.config.osc_cooldown_ms = (*ms).min(MAX_OSC_COOLDOWN_MS);
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetSilenceThresholdSecs(secs) => {
                let toml_val = {
                    let mut guard = self.runtime.state.write();
                    guard.set_silence_threshold_secs(*secs);
                    guard.config.to_toml()
                };
                self.runtime.signal_silence_monitor();
                ACTIONS.save_config_and_notify(toml_val)
            }
            NotificationsMessage::SetActivityWatchAllTabs(v) => {
                let toml_val = {
                    let mut guard = self.runtime.state.write();
                    guard.config.alerts.activity_watch_all_tabs = *v;
                    guard.config.to_toml()
                };
                self.runtime.refresh_observer_interest();
                ACTIONS.save_config_and_notify(toml_val)
            }
            NotificationsMessage::SetActivityCooldownSecs(secs) => {
                let mut guard = self.runtime.state.write();
                guard.set_activity_cooldown_secs(*secs);
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetShowInAppToast(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.alerts.show_in_app_toast = *v;
                if !*v {
                    guard.active_toasts.clear();
                }
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::ToggleCurrentTabSilenceWatch => {
                if let Some(sid) = self.resolve_current_session(None) {
                    self.toggle_silence_for_session(sid)
                } else {
                    Vec::new()
                }
            }
            NotificationsMessage::ToggleCurrentTabActivityWatch => {
                if let Some(sid) = self.resolve_current_session(None) {
                    self.toggle_activity_for_session(sid)
                } else {
                    Vec::new()
                }
            }
            NotificationsMessage::ToggleSessionSilenceWatch(sid) => {
                self.toggle_silence_for_session(*sid)
            }
            NotificationsMessage::ToggleSessionActivityWatch(sid) => {
                self.toggle_activity_for_session(*sid)
            }
            NotificationsMessage::DismissAlertToast(id) => {
                let _ = self.runtime.state.write().dismiss_toast(*id);
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::DispatchTriggerMatch(dispatch) => {
                self.runtime.handle_trigger_match(dispatch.clone());
                if let Some(app) = cx {
                    for p in self.runtime.drain_pending_os_notifications() {
                        Self::dispatch_payload(p, app);
                    }
                }
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetPushOnCommandFinished(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.push.routing.on_command_finished = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetPushOnTriggerMatch(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.push.routing.on_trigger_match = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetPushOnSilenceAlert(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.push.routing.on_silence_alert = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetPushOnActivityAlert(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.push.routing.on_activity_alert = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SelectPushChannel(channel) => {
                self.runtime.state.write().selected_push_channel = *channel;
                self.inputs.focused = None;
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetPushChannelEnabled { channel, enabled } => {
                let mut guard = self.runtime.state.write();
                match channel {
                    PushChannelKind::Ntfy => guard.config.push.ntfy.enabled = *enabled,
                    PushChannelKind::Webhook => guard.config.push.webhook.enabled = *enabled,
                    PushChannelKind::Slack => guard.config.push.slack.enabled = *enabled,
                    PushChannelKind::Telegram => guard.config.push.telegram.enabled = *enabled,
                }
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetNtfyPriority(prio) => {
                let mut guard = self.runtime.state.write();
                guard.config.push.ntfy.priority = *prio;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SetWebhookUseBearer(v) => {
                let mut guard = self.runtime.state.write();
                guard.config.push.webhook.use_bearer_prefix = *v;
                ACTIONS.save_config_and_notify(guard.config.to_toml())
            }
            NotificationsMessage::SaveChannelSecret(slot) => self.save_channel_secret_async(*slot),
            NotificationsMessage::ClearChannelSecret(slot) => {
                self.clear_channel_secret_async(*slot)
            }
            NotificationsMessage::ToggleSecretReveal(slot) => {
                let next = !self.inputs.is_revealed(*slot);
                self.inputs.reveal_secret.insert(*slot, next);
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SendChannelTest(channel) => {
                self.send_channel_test_async(*channel)
            }
            NotificationsMessage::DismissPushBanner => {
                self.runtime.state.write().push_banner = None;
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::FocusField(field) => {
                self.inputs.focused = *field;
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetFieldSelection {
                field,
                anchor,
                cursor,
            } => {
                self.inputs.focused = Some(*field);
                self.inputs
                    .field_mut(*field)
                    .set_selection(*anchor, *cursor);
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::ClearField(field) => {
                if field.secret_slot().is_some() {
                    self.inputs.field_mut(*field).zeroize_and_clear();
                    self.inputs.focused = Some(*field);
                    vec![HostAction::NotifyPluginUi]
                } else {
                    self.inputs.field_mut(*field).set_text(String::new());
                    self.inputs.focused = Some(*field);
                    self.commit_non_secret_field(*field)
                }
            }
            NotificationsMessage::FocusIgnoredInput(focused) => {
                self.inputs.focused = focused.then_some(NotificationInputField::IgnoredCommands);
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::SetIgnoredSelection { anchor, cursor } => {
                self.inputs.focused = Some(NotificationInputField::IgnoredCommands);
                self.inputs.ignored_commands.set_selection(*anchor, *cursor);
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::ClearIgnoredInput => {
                self.inputs.ignored_commands.set_text(String::new());
                self.inputs.focused = Some(NotificationInputField::IgnoredCommands);
                self.commit_non_secret_field(NotificationInputField::IgnoredCommands)
            }
            NotificationsMessage::ClearHistory => {
                self.runtime.state.write().clear_history();
                vec![HostAction::NotifyPluginUi]
            }
            NotificationsMessage::FocusHistoryTarget { tab_id, pane_id } => {
                vec![
                    HostAction::CloseSettings,
                    HostAction::FocusSession {
                        tab_id: *tab_id,
                        pane_id: *pane_id,
                    },
                ]
            }
            NotificationsMessage::SendTestNotification => {
                if let Some(app) = cx {
                    self.send_test_notification(app)
                } else {
                    self.runtime.state.write().test_sent_feedback = true;
                    vec![HostAction::NotifyPluginUi]
                }
            }
            NotificationsMessage::OpenCommandBlocksSettings => {
                self.inputs.focused = None;
                vec![HostAction::open_settings_tab("command_blocks")]
            }
            NotificationsMessage::OpenSettingsTab => {
                vec![HostAction::open_settings_tab(TAB_NOTIFICATIONS)]
            }
            NotificationsMessage::ResetDefaults => {
                let default_cfg = NotificationsConfig::default();
                self.inputs.zeroize_all_secrets();
                self.inputs.sync_non_secret_from_config(&default_cfg);
                self.inputs.focused = None;
                let toml_val = {
                    let mut guard = self.runtime.state.write();
                    guard.config = default_cfg;
                    guard.test_sent_feedback = false;
                    guard.push_banner = None;
                    guard.push_channel_status.clear();
                    guard.config.to_toml()
                };
                self.runtime.refresh_observer_interest();
                self.runtime.signal_silence_monitor();
                ACTIONS.save_config_and_notify(toml_val)
            }
        }
    }
}

const fn slot_channel(slot: PushSecretSlot) -> PushChannelKind {
    match slot {
        PushSecretSlot::NtfyToken => PushChannelKind::Ntfy,
        PushSecretSlot::WebhookAuthToken => PushChannelKind::Webhook,
        PushSecretSlot::SlackWebhookUrl => PushChannelKind::Slack,
        PushSecretSlot::TelegramBotToken => PushChannelKind::Telegram,
    }
}

impl UiPlugin for NotificationsUiPlugin {
    fn id(&self) -> PluginId {
        PluginId::from(PLUGIN_ID)
    }

    fn capabilities(&self) -> PluginCapabilities {
        CAPABILITIES
    }

    fn priority(&self) -> i32 {
        68
    }

    fn subscribed_events(&self) -> HookFlags {
        SUBSCRIBED_HOOKS
    }

    fn wants_input(&self, view: &WorkspaceRenderView<'_>) -> bool {
        self.focused_field_is_active(view)
    }

    fn on_activate(
        &mut self,
        config: Option<&toml::Value>,
        _config_root: &Path,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        {
            let mut guard = self.runtime.state.write();
            if !guard.active {
                guard.activate_with(config);
            }
        }
        self.sync_inputs_from_config();
        self.inputs.focused = None;
        self.ensure_background_tasks(window, cx);
        self.runtime.spawn_probe_keychain_presence();
        vec![HostAction::NotifyPluginUi]
    }

    fn on_deactivate(&mut self, _window: &mut Window, cx: &mut App) -> Vec<HostAction> {
        self.inputs.focused = None;
        self.inputs.zeroize_all_secrets();
        self.silence_task = None;
        self.ui_wakeup_task = None;
        let tags = self.runtime.state.write().deactivate();
        self.runtime.dispatcher.reset_rate_limits();
        self.runtime.silence_notify.notify_waiters();
        self.runtime.ui_notify.notify_waiters();
        self.runtime.refresh_observer_interest();
        Self::dismiss_tags(tags, cx);
        vec![HostAction::NotifyPluginUi]
    }

    fn handle_event(
        &mut self,
        event: &HostEvent,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_background_tasks(window, cx);
        match event {
            HostEvent::CommandFinished {
                window_id,
                tab_id,
                pane_id,
                session_id,
                block_id,
                command,
                exit_code,
                duration_ms,
                cwd: _,
                session_title,
                window_focused,
                pane_focused,
            } => {
                let payload = {
                    let mut guard = self.runtime.state.write();
                    if !guard.active {
                        return Vec::new();
                    }
                    guard.record_session_binding(
                        *session_id,
                        *window_id,
                        *tab_id,
                        *pane_id,
                        session_title,
                    );
                    let input = CommandFinishedInput {
                        window_id: *window_id,
                        tab_id: *tab_id,
                        pane_id: *pane_id,
                        block_id: *block_id,
                        command,
                        exit_code: *exit_code,
                        duration_ms: *duration_ms,
                        session_title,
                        window_focused: *window_focused,
                        pane_focused: *pane_focused,
                    };
                    let eval = evaluate_command_finished(&guard.config, &input);
                    if let Some(ref p) = eval {
                        guard.track_sent_notification(
                            p.tag.clone(),
                            *session_id,
                            *tab_id,
                            *pane_id,
                        );
                        guard.record_history_item(HistoryRecordInput {
                            tag: p.tag.clone(),
                            kind: NotificationHistoryKind::CommandFinished {
                                exit_code: *exit_code,
                                duration_ms: *duration_ms,
                            },
                            title: p.title.clone(),
                            body: p.body.clone(),
                            session_id: Some(*session_id),
                            tab_id: Some(*tab_id),
                            pane_id: Some(*pane_id),
                            session_label: session_title.clone(),
                        });
                    }
                    eval
                };
                if let Some(payload) = payload {
                    tracing::debug!(
                        tag = %payload.tag,
                        title = %payload.title,
                        "dispatching command completion system notification"
                    );
                    let failed = matches!(exit_code, Some(c) if *c != 0);
                    self.runtime.spawn_routed_push(PushMessage::new(
                        PushEventKind::CommandFinished,
                        payload.title.clone(),
                        payload.body.clone(),
                        session_title.clone(),
                        failed,
                    ));
                    Self::dispatch_payload(payload, cx);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::TerminalNotification {
                session_id,
                pane_id,
                tab_id,
                window_id,
                window_focused,
                pane_focused,
                notification,
            } => {
                let resolved_binding = self.resolve_session_binding(*session_id);
                let result = {
                    let mut guard = self.runtime.state.write();
                    if !guard.active {
                        return Vec::new();
                    }
                    let eff_window_id =
                        window_id.or_else(|| resolved_binding.as_ref().map(|b| b.window_id));
                    let eff_tab_id = tab_id.or_else(|| resolved_binding.as_ref().map(|b| b.tab_id));
                    let eff_pane_id =
                        pane_id.or_else(|| resolved_binding.as_ref().map(|b| b.pane_id));
                    let session_title = guard
                        .session_titles
                        .get(session_id)
                        .cloned()
                        .or_else(|| resolved_binding.as_ref().map(|b| b.title.clone()))
                        .unwrap_or_default();

                    if let (Some(win), Some(tab), Some(pane)) =
                        (eff_window_id, eff_tab_id, eff_pane_id)
                    {
                        guard.record_session_binding(*session_id, win, tab, pane, &session_title);
                    }

                    let seq = guard.allocate_seq();
                    let input = TerminalNotificationInput {
                        session_id: *session_id,
                        window_id: eff_window_id,
                        tab_id: eff_tab_id,
                        pane_id: eff_pane_id,
                        session_title: &session_title,
                        window_focused: *window_focused,
                        pane_focused: *pane_focused,
                        seq,
                        notification,
                    };
                    let Some(payload) = evaluate_terminal_notification(&guard.config, &input)
                    else {
                        return Vec::new();
                    };
                    if !guard.check_and_record_osc_rate_limit(
                        *session_id,
                        notification.urgency,
                        Instant::now(),
                    ) {
                        tracing::debug!(
                            session_id = session_id.as_u64(),
                            source = ?notification.source,
                            "rate-limited OSC terminal notification"
                        );
                        return Vec::new();
                    }
                    guard.track_sent_notification_opt(
                        payload.tag.clone(),
                        *session_id,
                        eff_tab_id,
                        eff_pane_id,
                    );
                    guard.record_history_item(HistoryRecordInput {
                        tag: payload.tag.clone(),
                        kind: NotificationHistoryKind::TerminalOsc {
                            source: notification.source,
                            urgency: notification.urgency,
                            protocol_id: notification.id.clone(),
                        },
                        title: payload.title.clone(),
                        body: payload.body.clone(),
                        session_id: Some(*session_id),
                        tab_id: eff_tab_id,
                        pane_id: eff_pane_id,
                        session_label: session_title.clone(),
                    });
                    Some((payload, session_title))
                };
                if let Some((payload, session_title)) = result {
                    tracing::debug!(
                        tag = %payload.tag,
                        title = %payload.title,
                        source = ?notification.source,
                        urgency = ?notification.urgency,
                        "dispatching OSC terminal desktop notification"
                    );
                    self.runtime.spawn_routed_push(PushMessage::new(
                        PushEventKind::TriggerMatch,
                        payload.title.clone(),
                        payload.body.clone(),
                        if session_title.is_empty() {
                            "Pawsh".to_string()
                        } else {
                            session_title
                        },
                        notification.urgency == NotificationUrgency::Critical,
                    ));
                    Self::dispatch_payload(payload, cx);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::SessionBell { session_id } => {
                let Some(binding) = self.resolve_session_binding(*session_id) else {
                    return Vec::new();
                };
                let window_focused = window.is_window_active();
                let payload = {
                    let mut guard = self.runtime.state.write();
                    if !guard.active || !guard.config.enabled || !guard.config.notify_on_bell {
                        return Vec::new();
                    }
                    let pane_focused = match (guard.active_tab, guard.active_pane) {
                        (Some(tab), Some(pane)) => tab == binding.tab_id && pane == binding.pane_id,
                        (Some(tab), None) => tab == binding.tab_id,
                        (None, Some(pane)) => pane == binding.pane_id,
                        (None, None) => true,
                    };
                    let Some(payload) =
                        evaluate_bell(&guard.config, &binding, window_focused, pane_focused)
                    else {
                        return Vec::new();
                    };
                    if !guard.check_and_record_bell_cooldown(*session_id, Instant::now()) {
                        return Vec::new();
                    }
                    guard.track_sent_notification(
                        payload.tag.clone(),
                        *session_id,
                        binding.tab_id,
                        binding.pane_id,
                    );
                    guard.record_history_item(HistoryRecordInput {
                        tag: payload.tag.clone(),
                        kind: NotificationHistoryKind::TerminalBell,
                        title: payload.title.clone(),
                        body: payload.body.clone(),
                        session_id: Some(*session_id),
                        tab_id: Some(binding.tab_id),
                        pane_id: Some(binding.pane_id),
                        session_label: binding.title,
                    });
                    Some(payload)
                };
                if let Some(payload) = payload {
                    Self::dispatch_payload(payload, cx);
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::SessionBackgroundActivity { session_id } => {
                let resolved = self.resolve_session_binding(*session_id);
                let outcome = {
                    let mut guard = self.runtime.state.write();
                    if !guard.active {
                        return Vec::new();
                    }
                    if let Some(ref b) = resolved {
                        guard.record_session_binding(
                            *session_id,
                            b.window_id,
                            b.tab_id,
                            b.pane_id,
                            &b.title,
                        );
                    }
                    let alerts_cfg = guard.config.alerts.clone();
                    guard
                        .alerts
                        .record_output(*session_id, Instant::now(), &alerts_cfg, true)
                };
                if outcome.silence_rearmed {
                    self.runtime.signal_silence_monitor();
                }
                if let Some(alert) = outcome.activity_alert {
                    self.runtime.deliver_fired_alert(alert);
                    for p in self.runtime.drain_pending_os_notifications() {
                        Self::dispatch_payload(p, cx);
                    }
                    return vec![HostAction::NotifyPluginUi];
                }
                if outcome.ui_dirty {
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::SessionOpened { session_id, target } => {
                self.runtime
                    .state
                    .write()
                    .update_session_title(*session_id, &target.display_label());
                Vec::new()
            }
            HostEvent::TabOpened { tab_id, session_id } => {
                let mut guard = self.runtime.state.write();
                guard
                    .alerts
                    .update_session_meta(*session_id, None, Some(*tab_id), None, None);
                Vec::new()
            }
            HostEvent::TabClosed { tab_id } => {
                let changed = self.runtime.state.write().alerts.forget_tab(*tab_id);
                if changed {
                    self.runtime.refresh_observer_interest();
                    self.runtime.signal_silence_monitor();
                    return vec![HostAction::NotifyPluginUi];
                }
                Vec::new()
            }
            HostEvent::SessionTitleChanged { session_id, title } => {
                self.runtime
                    .state
                    .write()
                    .update_session_title(*session_id, title);
                Vec::new()
            }
            HostEvent::ActiveTabChanged(tab_id) => {
                let tags = self.runtime.state.write().take_tags_for_tab(*tab_id);
                Self::dismiss_tags(tags, cx);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::ActivePaneChanged(pane_id) => {
                self.inputs.focused = None;
                let tags = self.runtime.state.write().take_tags_for_pane(*pane_id);
                Self::dismiss_tags(tags, cx);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::SessionClosed { session_id } => {
                let tags = self.runtime.state.write().forget_session(*session_id);
                self.runtime.refresh_observer_interest();
                self.runtime.signal_silence_monitor();
                Self::dismiss_tags(tags, cx);
                vec![HostAction::NotifyPluginUi]
            }
            HostEvent::LocaleChanged(_) => vec![HostAction::NotifyPluginUi],
            _ => Vec::new(),
        }
    }

    fn handle_command(
        &mut self,
        command_id: &CommandId,
        view: &WorkspaceRenderView<'_>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_background_tasks(window, cx);
        match command_id.as_str() {
            CMD_TOGGLE => {
                let next = !self.runtime.state.read().config.enabled;
                self.process_message(&NotificationsMessage::SetEnabled(next), Some(cx))
            }
            CMD_TEST => self.process_message(&NotificationsMessage::SendTestNotification, Some(cx)),
            CMD_OPEN_SETTINGS => vec![HostAction::open_settings_tab(TAB_NOTIFICATIONS)],
            CMD_TOGGLE_SILENCE => {
                if let Some(sid) = self.resolve_current_session(Some(view)) {
                    self.toggle_silence_for_session(sid)
                } else {
                    Vec::new()
                }
            }
            CMD_TOGGLE_ACTIVITY => {
                if let Some(sid) = self.resolve_current_session(Some(view)) {
                    self.toggle_activity_for_session(sid)
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn handle_message(
        &mut self,
        msg: Box<dyn Any>,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<HostAction> {
        self.ensure_background_tasks(window, cx);
        let Ok(action) = msg.downcast::<NotificationsMessage>() else {
            return Vec::new();
        };
        self.process_message(&action, Some(cx))
    }

    fn handle_key_down(
        &mut self,
        keystroke: &Keystroke,
        view: &WorkspaceRenderView<'_>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Option<Vec<HostAction>> {
        if !self.focused_field_is_active(view) {
            if !Self::tab_is_interactive(view) {
                self.inputs.focused = None;
            }
            return None;
        }
        let field = self.inputs.focused?;
        if field == NotificationInputField::IgnoredCommands
            && !self.runtime.state.read().config.enabled
        {
            return None;
        }

        if is_escape_key(keystroke) {
            self.inputs.focused = None;
            if field.secret_slot().is_none() {
                let actions = self.commit_non_secret_field(field);
                self.sync_inputs_from_config();
                return Some(actions);
            }
            return Some(vec![HostAction::NotifyPluginUi]);
        }

        if FormKeyDispatch::is_submit_key(keystroke) {
            if let Some(slot) = field.secret_slot() {
                self.inputs.focused = None;
                return Some(self.save_channel_secret_async(slot));
            }
            self.inputs.focused = None;
            let actions = self.commit_non_secret_field(field);
            self.sync_inputs_from_config();
            return Some(actions);
        }

        let is_masked = field
            .secret_slot()
            .is_some_and(|slot| !self.inputs.is_revealed(slot));
        let has_cmd = keystroke.modifiers.control || keystroke.modifiers.platform;
        let outcome = self
            .inputs
            .field_mut(field)
            .handle_keystroke(keystroke, cx, is_masked);

        match outcome {
            TextEditOutcome::TextChanged => Some(self.commit_non_secret_field(field)),
            TextEditOutcome::SelectionChanged => Some(vec![HostAction::NotifyPluginUi]),
            TextEditOutcome::Ignored => {
                if !has_cmd
                    && !keystroke.modifiers.alt
                    && !keystroke.modifiers.function
                    && keystroke.key == "space"
                    && field == NotificationInputField::IgnoredCommands
                    && self.inputs.field_mut(field).insert_str(" ")
                {
                    return Some(self.commit_non_secret_field(field));
                }
                None
            }
        }
    }

    fn handle_copy(&self, view: &WorkspaceRenderView<'_>) -> Option<String> {
        if !self.focused_field_is_active(view) {
            return None;
        }
        let field = self.inputs.focused?;
        let masked = field
            .secret_slot()
            .is_some_and(|slot| !self.inputs.is_revealed(slot));
        Some(FormKeyDispatch::handle_copy(
            self.inputs.field(field),
            masked,
        ))
    }

    fn handle_paste(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.focused_field_is_active(view) {
            return None;
        }
        let field = self.inputs.focused?;
        let clean = if field == NotificationInputField::IgnoredCommands {
            text.replace(['\r', '\n'], ", ")
        } else {
            text.replace(['\r', '\n'], "")
        };
        if self.inputs.field_mut(field).insert_str(&clean) {
            Some(self.commit_non_secret_field(field))
        } else {
            Some(vec![HostAction::NotifyPluginUi])
        }
    }

    fn handle_text_input(
        &mut self,
        text: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<Vec<HostAction>> {
        if !self.focused_field_is_active(view) {
            return None;
        }
        let field = self.inputs.focused?;
        if self.inputs.field_mut(field).insert_str(text) {
            Some(self.commit_non_secret_field(field))
        } else {
            Some(vec![HostAction::NotifyPluginUi])
        }
    }

    fn render_tab_badge(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        chrome::render_tab_badge(&self.runtime, tab, view)
    }

    fn render_status_segments(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        chrome::render_status_segments(&self.runtime, align, view, sink)
    }

    fn render_pane_overlay(
        &self,
        ctx: &PaneOverlayContext<'_>,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        chrome::render_pane_overlay(&self.runtime, ctx, view, sink)
    }

    fn settings_tabs(&self) -> Vec<SettingsTabDescriptor> {
        vec![SettingsTabDescriptor {
            id: TAB_NOTIFICATIONS.to_string(),
            owner: PluginId::from(PLUGIN_ID),
            label: i18n::NotificationsKey::TabTitle.key().to_string(),
            icon_path: Some(IconName::Bell.asset_path().to_string()),
            priority: 68,
        }]
    }

    fn settings_tab_description(
        &self,
        tab_id: &str,
        _view: &WorkspaceRenderView<'_>,
    ) -> Option<String> {
        (tab_id == TAB_NOTIFICATIONS)
            .then(|| i18n::NotificationsKey::TabDescription.key().to_string())
    }

    fn settings_sub_sections(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
    ) -> Vec<pawsh_plugin_api::SettingsSubSectionDescriptor> {
        if tab_id != TAB_NOTIFICATIONS {
            return Vec::new();
        }
        let snapshot = self.runtime.state.read().clone();
        if !snapshot.active {
            return Vec::new();
        }
        settings_tab::build_settings_sub_sections(&snapshot, view)
    }

    fn render_settings_overview_header(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_NOTIFICATIONS {
            return None;
        }
        let snapshot = self.runtime.state.read().clone();
        if !snapshot.active {
            return None;
        }
        Some(settings_tab::render_settings_overview_header(
            &snapshot, view, sink,
        ))
    }

    fn render_settings_sub_section(
        &self,
        tab_id: &str,
        sub_section_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_NOTIFICATIONS {
            return None;
        }
        let snapshot = self.runtime.state.read().clone();
        if !snapshot.active {
            return None;
        }
        settings_tab::render_settings_sub_section(
            sub_section_id,
            &snapshot,
            &self.inputs,
            view,
            sink,
        )
    }

    fn clear_settings_input_focus(&mut self) {
        self.inputs.focused = None;
    }

    fn settings_search_items(&self, _view: &WorkspaceRenderView<'_>) -> Vec<SettingsSearchItem> {
        chrome::settings_search_items()
    }

    fn render_settings_tab(
        &self,
        tab_id: &str,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Option<AnyElement> {
        if tab_id != TAB_NOTIFICATIONS {
            return None;
        }
        let snapshot = self.runtime.state.read().clone();
        if !snapshot.active {
            return None;
        }
        Some(settings_tab::render_settings_tab(
            &snapshot,
            &self.inputs,
            view,
            sink,
        ))
    }
}
