//! Shared runtime coordinator, decoupled trigger-match router service, and dynamic
//! [`TerminalOutputObserver`] powering Silence/Activity Alerts and async Remote Push Channels.

use crate::alerts::{ActiveAlertToast, AlertKind, AlertToastTone, FiredAlert, IN_APP_TOAST_TTL_MS};
use crate::credentials::NotificationsCredentialVault;
use crate::i18n;
use crate::push::{PushDispatcher, PushError, PushEventKind, PushMessage};
use crate::state::{
    ChannelDeliveryStatus, HistoryRecordInput, NotificationHistoryKind, NotificationPayload,
    NotificationsState, PushFeedbackBanner, TriggerMatchDispatch,
};
use parking_lot::{Mutex, RwLock};
use pawsh_core::global_i18n;
use pawsh_plugin_api::{
    NotificationUrgency, ObserverInterest, TerminalOutputObserver, TerminalOutputObserverRegistry,
    TerminalRawChunkEvent, WorkspaceHub,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use tokio::sync::Notify;

/// Shared thread-safe runtime synchronizing domain lifecycle, GPUI companion UI,
/// dynamic terminal output observer, silence timer, and async remote push workers.
pub struct NotificationsRuntime {
    pub state: RwLock<NotificationsState>,
    pub dispatcher: Arc<PushDispatcher>,
    pub(crate) hub: RwLock<Option<Arc<dyn WorkspaceHub>>>,
    pub(crate) observers: RwLock<Option<Arc<TerminalOutputObserverRegistry>>>,
    pub(crate) async_rt: RwLock<Option<tokio::runtime::Handle>>,
    pub(crate) silence_notify: Arc<Notify>,
    pub(crate) ui_notify: Arc<Notify>,
    pending_os_notifications: Mutex<Vec<NotificationPayload>>,
    ui_dirty: AtomicBool,
}

impl NotificationsRuntime {
    pub fn new(vault: NotificationsCredentialVault) -> Self {
        Self {
            state: RwLock::new(NotificationsState::default()),
            dispatcher: Arc::new(PushDispatcher::new(vault)),
            hub: RwLock::new(None),
            observers: RwLock::new(None),
            async_rt: RwLock::new(None),
            silence_notify: Arc::new(Notify::new()),
            ui_notify: Arc::new(Notify::new()),
            pending_os_notifications: Mutex::new(Vec::new()),
            ui_dirty: AtomicBool::new(false),
        }
    }

    pub fn refresh_observer_interest(&self) {
        if let Some(reg) = self.observers.read().as_ref() {
            let _ = reg.refresh_interest();
        }
    }

    pub fn signal_silence_monitor(&self) {
        self.silence_notify.notify_one();
    }

    pub fn signal_ui_dirty(&self) {
        self.ui_dirty.store(true, Ordering::Release);
        self.ui_notify.notify_one();
    }

    pub fn queue_os_notification(&self, payload: NotificationPayload) {
        self.pending_os_notifications.lock().push(payload);
        self.signal_ui_dirty();
    }

    pub fn has_pending_ui_work(&self) -> bool {
        self.ui_dirty.load(Ordering::Acquire) || !self.pending_os_notifications.lock().is_empty()
    }

    pub fn drain_pending_os_notifications(&self) -> Vec<NotificationPayload> {
        self.ui_dirty.store(false, Ordering::Release);
        std::mem::take(&mut *self.pending_os_notifications.lock())
    }

    pub(crate) fn resolve_tokio_handle(&self) -> Option<tokio::runtime::Handle> {
        let bound = self.async_rt.read().clone();
        if let Some(h) = bound {
            return Some(h);
        }
        tokio::runtime::Handle::try_current().ok()
    }

    /// Dispatches a routed remote push event asynchronously on the shared Tokio I/O runtime
    /// (zero blocking on the GPUI foreground thread). Surfaces any real channel delivery errors
    /// clearly as a banner + in-app toast so failures are never silent.
    pub fn spawn_routed_push(self: &Arc<Self>, message: PushMessage) {
        let push_cfg = {
            let guard = self.state.read();
            if !guard.active
                || !guard.config.push.has_any_enabled_channel()
                || !guard.config.push.routing.allows(message.event)
            {
                return;
            }
            guard.config.push.clone()
        };
        let Some(handle) = self.resolve_tokio_handle() else {
            tracing::debug!(
                event = message.event.as_str(),
                "skipping async remote push: no Tokio runtime handle bound"
            );
            return;
        };

        let rt = Arc::clone(self);
        handle.spawn(async move {
            let outcomes = rt.dispatcher.dispatch_routed(&push_cfg, &message).await;
            let mut any_error = false;
            for (channel, res) in outcomes {
                match res {
                    Ok(receipt) => {
                        tracing::debug!(
                            channel = channel.slug(),
                            status = receipt.status_code,
                            event = message.event.as_str(),
                            "remote push notification delivered"
                        );
                    }
                    Err(PushError::Disabled(_) | PushError::RateLimited { .. }) => {
                        tracing::debug!(
                            channel = channel.slug(),
                            event = message.event.as_str(),
                            "remote push notification skipped/rate-limited"
                        );
                    }
                    Err(err) => {
                        any_error = true;
                        let err_text = err.to_string();
                        tracing::warn!(
                            channel = channel.slug(),
                            event = message.event.as_str(),
                            error = %err_text,
                            "remote push notification delivery failed"
                        );
                        let i18n = global_i18n();
                        let summary = i18n.fmt(i18n::NotificationsKey::settings_push_test_err(
                            channel.display_name(),
                            &err_text,
                        ));
                        let now_ms = pawsh_core::time::unix_epoch_ms();
                        let mut guard = rt.state.write();
                        if !guard.active {
                            return;
                        }
                        guard.push_channel_status.insert(
                            channel,
                            ChannelDeliveryStatus {
                                is_error: true,
                                message: err_text,
                            },
                        );
                        guard.push_banner = Some(PushFeedbackBanner {
                            is_error: true,
                            message: summary.clone(),
                        });
                        if guard.config.alerts.show_in_app_toast {
                            guard.push_alert_toast(ActiveAlertToast {
                                id: 0,
                                title: channel.display_name().to_string(),
                                body: summary,
                                kind: AlertToastTone::Danger,
                                tab_id: None,
                                pane_id: None,
                                created_at_ms: now_ms,
                                expires_at_ms: now_ms.saturating_add(IN_APP_TOAST_TTL_MS),
                            });
                        }
                    }
                }
            }
            if any_error {
                rt.signal_ui_dirty();
            }
        });
    }

    /// Probes non-secret OS keychain credential presence asynchronously off the UI thread.
    pub fn spawn_probe_keychain_presence(self: &Arc<Self>) {
        let Some(handle) = self.resolve_tokio_handle() else {
            return;
        };
        let rt = Arc::clone(self);
        handle.spawn(async move {
            match rt.dispatcher.vault().probe_all_slots().await {
                Ok(presence) => {
                    let mut guard = rt.state.write();
                    if guard.active {
                        guard.keychain_presence = presence;
                        drop(guard);
                        rt.signal_ui_dirty();
                    }
                }
                Err(err) => {
                    tracing::warn!(error = %err, "failed to probe notifications keychain presence");
                }
            }
        });
    }

    /// Dispatches a fired Silence or Activity alert to OS notifications, in-app toast,
    /// notification history, and enabled remote push channels.
    pub fn deliver_fired_alert(self: &Arc<Self>, alert: FiredAlert) {
        let (push_event, toast_tone, history_kind) = match alert.kind {
            AlertKind::Silence { threshold_secs } => (
                PushEventKind::SilenceAlert,
                AlertToastTone::Warning,
                NotificationHistoryKind::SilenceAlert { threshold_secs },
            ),
            AlertKind::Activity => (
                PushEventKind::ActivityAlert,
                AlertToastTone::Accent,
                NotificationHistoryKind::ActivityAlert,
            ),
        };
        let now_ms = pawsh_core::time::unix_epoch_ms();
        let should_os_notify = {
            let mut guard = self.state.write();
            if !guard.active {
                return;
            }
            guard.track_sent_notification_opt(
                alert.tag.clone(),
                alert.session_id,
                alert.tab_id,
                alert.pane_id,
            );
            guard.record_history_item(HistoryRecordInput {
                tag: alert.tag.clone(),
                kind: history_kind,
                title: alert.title.clone(),
                body: alert.body.clone(),
                session_id: Some(alert.session_id),
                tab_id: alert.tab_id,
                pane_id: alert.pane_id,
                session_label: alert.session_label.clone(),
            });
            if guard.config.alerts.show_in_app_toast {
                guard.push_alert_toast(ActiveAlertToast {
                    id: 0,
                    title: alert.title.clone(),
                    body: alert.body.clone(),
                    kind: toast_tone,
                    tab_id: alert.tab_id,
                    pane_id: alert.pane_id,
                    created_at_ms: now_ms,
                    expires_at_ms: now_ms.saturating_add(IN_APP_TOAST_TTL_MS),
                });
            }
            guard.config.enabled
        };

        if should_os_notify {
            self.queue_os_notification(NotificationPayload {
                tag: alert.tag,
                title: alert.title.clone(),
                body: alert.body.clone(),
            });
        } else {
            self.signal_ui_dirty();
        }

        self.spawn_routed_push(PushMessage::new(
            push_event,
            alert.title,
            alert.body,
            alert.session_label,
            false,
        ));
    }

    /// Routes an external trigger-match notification into history, optional OS notification,
    /// and remote push channels under `routing.on_trigger_match`.
    pub fn handle_trigger_match(self: &Arc<Self>, dispatch: TriggerMatchDispatch) {
        let now_ms = pawsh_core::time::unix_epoch_ms();
        let tag = format!(
            "pawsh.trigger.routed.{}.{}",
            dispatch.session_id.as_u64(),
            now_ms
        );
        let should_os_notify = {
            let mut guard = self.state.write();
            if !guard.active {
                return;
            }
            guard.track_sent_notification_opt(
                tag.clone(),
                dispatch.session_id,
                dispatch.tab_id,
                dispatch.pane_id,
            );
            guard.record_history_item(HistoryRecordInput {
                tag: tag.clone(),
                kind: NotificationHistoryKind::TriggerMatch,
                title: dispatch.title.clone(),
                body: dispatch.body.clone(),
                session_id: Some(dispatch.session_id),
                tab_id: dispatch.tab_id,
                pane_id: dispatch.pane_id,
                session_label: dispatch.session_label.clone(),
            });
            guard.config.enabled
        };

        if should_os_notify {
            self.queue_os_notification(NotificationPayload {
                tag,
                title: dispatch.title.clone(),
                body: dispatch.body.clone(),
            });
        } else {
            self.signal_ui_dirty();
        }

        self.spawn_routed_push(PushMessage::new(
            PushEventKind::TriggerMatch,
            dispatch.title,
            dispatch.body,
            dispatch.session_label,
            dispatch.urgency == NotificationUrgency::Critical,
        ));
    }
}

/// Decoupled runtime service registered in `ServiceRegistry` so peer plugins can route
/// trigger-match notifications into `pawsh.notifications` with zero compile-time coupling.
#[derive(Clone)]
pub struct NotificationTriggerRouter {
    pub(crate) runtime: Arc<NotificationsRuntime>,
}

impl NotificationTriggerRouter {
    /// Routes a matched trigger event through `pawsh.notifications` (history + OS + remote push).
    pub fn route_trigger_match(&self, dispatch: TriggerMatchDispatch) {
        self.runtime.handle_trigger_match(dispatch);
    }
}

/// Non-blocking dynamic [`TerminalOutputObserver`] powering Silence & Activity Alerts.
///
/// Declares [`ObserverInterest::EMPTY`] when zero sessions are watched so `pawsh-term`
/// remains on its ~1ns zero-overhead fast path whenever no watches are armed.
pub(crate) struct NotificationsOutputObserver {
    pub(crate) runtime: Arc<NotificationsRuntime>,
}

impl TerminalOutputObserver for NotificationsOutputObserver {
    fn interest(&self) -> ObserverInterest {
        let guard = self.runtime.state.read();
        if guard.active && guard.alerts.needs_output_observer(&guard.config.alerts) {
            ObserverInterest::RAW_OUTPUT
        } else {
            ObserverInterest::EMPTY
        }
    }

    fn on_raw_chunk(&self, event: &TerminalRawChunkEvent) {
        if !event.is_output || event.bytes.is_empty() {
            return;
        }
        let outcome = {
            let mut guard = self.runtime.state.write();
            if !guard.active {
                return;
            }
            let alerts_cfg = guard.config.alerts.clone();
            guard
                .alerts
                .record_output(event.session_id, Instant::now(), &alerts_cfg, false)
        };
        if outcome.silence_rearmed {
            self.runtime.signal_silence_monitor();
        }
        if let Some(alert) = outcome.activity_alert {
            self.runtime.deliver_fired_alert(alert);
        } else if outcome.ui_dirty {
            self.runtime.signal_ui_dirty();
        }
    }
}
