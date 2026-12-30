//! Titlebar, tab badge, sidebar wrapper, status bar, and terminal banner rendering for `SshUiPlugin`.

use super::ACTIONS;
use super::SshUiPlugin;
use crate::OVERLAY_HOST_EDITOR;
use crate::OVERLAY_TOTP_CODE;
use crate::i18n::SshKey;
use crate::latency::LatencyBadgeVariant;
use crate::latency::render_latency_badge;
use crate::session_banner::render_legacy_compat_badge;
use crate::session_banner::render_legacy_crypto_banner;
use crate::session_banner::render_session_warning_bar;
use crate::sidebar::compute_sidebar_width;
use crate::sidebar::render_ssh_sidebar;
use crate::state::SshUiMessage;
use gpui_kit::AnyElement;
use gpui_kit::FontWeight;
use gpui_kit::InteractiveElement;
use gpui_kit::IntoElement;
use gpui_kit::MouseButton;
use gpui_kit::ParentElement;
use gpui_kit::Styled;
use gpui_kit::Window;
use gpui_kit::div;
use pawsh_core::ConnectionState;
use pawsh_plugin_api::HostAction;
use pawsh_plugin_api::OverlayId;
use pawsh_plugin_api::StatusAlign;
use pawsh_plugin_api::TerminalBarDock;
use pawsh_plugin_api::TitlebarSlot;
use pawsh_ssh::ReconnectNoticeState;
use pawsh_ssh::SSH_TRANSPORT_ID;
use pawsh_ssh::SshProfile;
use pawsh_ui::HostActionSink;
use pawsh_ui::ICON_TOOLBAR;
use pawsh_ui::IconName;
use pawsh_ui::SidebarRenderOutput;
use pawsh_ui::TabSummary;
use pawsh_ui::WorkspaceRenderView;
use pawsh_ui::components::Button;
use pawsh_ui::components::ButtonVariant;
use pawsh_ui::components::Chip;
use pawsh_ui::components::ControlSize;
use pawsh_ui::components::DrawerContainer;
use pawsh_ui::components::DrawerDock;
use pawsh_ui::components::IconButton;
use pawsh_ui::components::StatusDot;
use pawsh_ui::components::Tone;
use pawsh_ui::ui_rem;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;

impl SshUiPlugin {
    pub(super) fn render_titlebar_slot_impl(
        &self,
        slot: TitlebarSlot,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if slot != TitlebarSlot::Left {
            return Vec::new();
        }
        // If another overlay replaced `OVERLAY_TOTP_CODE` or `OVERLAY_HOST_EDITOR` externally
        // without dispatching `CloseTotpViewer`, immediately stop the 1s tick task and wipe any
        // transient TOTP secret bytes from RAM.
        let active_ov = view.active_overlay.map(OverlayId::as_str);
        if active_ov != Some(OVERLAY_TOTP_CODE) && active_ov != Some(OVERLAY_HOST_EDITOR) {
            let st = self.shared.read();
            if st.totp_tick_needed.load(Ordering::Acquire) {
                st.totp_tick_needed.store(false, Ordering::Release);
            }
            if st.totp_viewer_open.swap(false, Ordering::AcqRel) {
                st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel);
                *st.totp_loaded_secret.write() = None;
            }
        } else if active_ov != Some(OVERLAY_TOTP_CODE) {
            let st = self.shared.read();
            if st.totp_viewer_open.swap(false, Ordering::AcqRel) {
                st.totp_viewer_generation.fetch_add(1, Ordering::AcqRel);
                *st.totp_loaded_secret.write() = None;
            }
        }
        let ct = &view.theme.components;
        let motion = view.effective_motion();
        let sidebar_open = self.shared.read().sidebar_open;
        let btn_box = view.chrome_metrics().titlebar_btn_box;
        let toggle_sink = Rc::clone(sink);

        let button = div()
            .flex_shrink_0()
            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                cx.stop_propagation();
            })
            .child(
                IconButton::new("ssh-titlebar-toggle-sidebar", IconName::Sidebar, ct)
                    .variant(ButtonVariant::Ghost)
                    .box_size(btn_box)
                    .icon_size(ICON_TOOLBAR)
                    .active(sidebar_open)
                    .tooltip_with_shortcut(
                        view.msg(SshKey::TooltipToggleSidebar),
                        if cfg!(target_os = "macos") {
                            "⌘B"
                        } else {
                            "Ctrl+Shift+B"
                        },
                    )
                    .motion(motion)
                    .on_click(move |window, cx| {
                        toggle_sink(ACTIONS.message(SshUiMessage::ToggleSidebar), window, cx);
                    }),
            )
            .into_any_element();

        vec![button]
    }

    pub(super) fn render_tab_badge_impl(
        &self,
        tab: &TabSummary,
        view: &WorkspaceRenderView<'_>,
    ) -> Option<AnyElement> {
        if !self.shared.read().active || tab.transport_id != SSH_TRANSPORT_ID {
            return None;
        }
        let session_id = tab.focused_session_id?;
        let legacy_badge = self
            .is_session_legacy(session_id, view)
            .then(|| render_legacy_compat_badge(view));
        let latency_badge = (tab.connection_state == ConnectionState::Connected)
            .then(|| {
                let st = self.shared.read();
                (st.latency_settings.enabled && st.latency_settings.show_in_tab_title)
                    .then(|| st.latency_tracker.get(session_id).cloned())
                    .flatten()
            })
            .flatten()
            .map(|sample| {
                render_latency_badge(
                    ("ssh-tab-rtt", tab.id.as_u64()),
                    &sample,
                    LatencyBadgeVariant::Tab,
                    view,
                    view.effective_motion(),
                    None,
                )
            });
        match (legacy_badge, latency_badge) {
            (None, None) => None,
            (Some(badge), None) | (None, Some(badge)) => Some(badge),
            (Some(legacy), Some(latency)) => Some(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(4.0))
                    .flex_shrink_0()
                    .child(legacy)
                    .child(latency)
                    .into_any_element(),
            ),
        }
    }

    pub(super) fn render_sidebar_impl(
        &mut self,
        view: &WorkspaceRenderView<'_>,
        window: &Window,
        sink: &HostActionSink,
    ) -> Option<SidebarRenderOutput> {
        let target_open = self.shared.read().sidebar_open;
        self.sidebar_presence.sync_policy(view.motion);
        if self.sidebar_presence.target_open() != target_open {
            self.sidebar_presence.set_open(target_open);
        }

        let _ = self
            .sidebar_presence
            .tick(window, view.motion, view.reduce_motion);
        if !self.sidebar_presence.is_visible() {
            return None;
        }

        let shared = self.shared.read();
        let target_width = compute_sidebar_width(shared.sidebar_width, view.viewport_metrics());
        self.filter_cache.ensure_fresh(
            &self.ui_state.sidebar_filter,
            shared.profiles_version,
            &shared.saved_profiles,
            &shared.imported_profiles,
        );

        let latency_snapshot = if shared.latency_settings.enabled {
            shared.latency_tracker.snapshot()
        } else {
            crate::latency::LatencyUiSnapshot::default()
        };

        let panel = render_ssh_sidebar(
            target_width,
            &shared.saved_profiles,
            &shared.imported_profiles,
            &self.filter_cache,
            &self.ui_state,
            &latency_snapshot,
            shared.ssh_config_sync.enabled,
            shared.ssh_config_sync_status.last_error.as_deref(),
            view,
            sink,
        );

        let is_animating = self.sidebar_presence.is_animating();
        let progress = self.sidebar_presence.clamped_value();
        let motion = view.effective_motion();
        let mut drawer_theme = view.theme.components;
        drawer_theme.surface = view.theme.sidebar_bg;
        let element = DrawerContainer::new(DrawerDock::Left, target_width, progress, &drawer_theme)
            .motion(motion)
            .child(panel)
            .into_any_element();

        Some(SidebarRenderOutput {
            element,
            is_animating,
        })
    }

    pub(super) fn render_status_segments_impl(
        &self,
        align: StatusAlign,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if align != StatusAlign::Left {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != SSH_TRANSPORT_ID {
            return Vec::new();
        }

        let theme = view.theme;
        let ct = &theme.components;
        let seg_h = view.chrome_metrics().status_segment_h;
        let motion = view.effective_motion();
        let session_id = session.id;
        let mut segments: Vec<AnyElement> = Vec::new();
        let mut actively_reconnecting = false;

        let is_active = self.shared.read().active;
        if is_active && self.is_session_legacy(session_id, view) {
            segments.push(render_legacy_compat_badge(view));
        }

        if is_active && session.connection_state == ConnectionState::Connected {
            let maybe_sample = {
                let st = self.shared.read();
                st.latency_settings
                    .enabled
                    .then(|| st.latency_tracker.get(session_id).cloned())
                    .flatten()
            };
            if let Some(sample) = maybe_sample {
                segments.push(render_latency_badge(
                    "ssh-statusbar-rtt",
                    &sample,
                    LatencyBadgeVariant::StatusBar,
                    view,
                    motion,
                    Some(Rc::clone(sink)),
                ));
            }
        }

        if let Some(notice) = self.ui_state.reconnect_notices.get(&session_id) {
            match &notice.state {
                ReconnectNoticeState::Reconnecting { attempt, .. } => {
                    actively_reconnecting = true;
                    let now_sink = Rc::clone(sink);
                    let cancel_sink = Rc::clone(sink);
                    let label =
                        if let Some(&max) = self.ui_state.reconnect_max_attempts.get(&session_id) {
                            view.fmt(SshKey::status_reconnecting_attempt_max(*attempt, max))
                        } else {
                            view.fmt(SshKey::status_reconnecting_attempt(*attempt))
                        };

                    segments.push(
                        div()
                            .id("ssh-statusbar-reconnecting-pill")
                            .h(ui_rem(seg_h))
                            .flex_shrink_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(4.0))
                            .child(
                                div()
                                    .h(ui_rem(seg_h))
                                    .px(ui_rem(7.0))
                                    .rounded(ui_rem(ct.radius_sm))
                                    .bg(theme.warning_tint())
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(ui_rem(5.0))
                                    .whitespace_nowrap()
                                    .text_size(ui_rem(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.warning)
                                    .child(
                                        StatusDot::from_tone(Tone::Warning, ct)
                                            .size(6.0)
                                            .pulsing("ssh-statusbar-reconnecting-dot", true)
                                            .motion(motion),
                                    )
                                    .child(label),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        Button::new(
                                            "ssh-statusbar-reconnect-now",
                                            view.msg(SshKey::StatusReconnectNow),
                                            ct,
                                        )
                                        .variant(ButtonVariant::Subtle)
                                        .size(ControlSize::Xs)
                                        .motion(motion)
                                        .on_click(
                                            move |window, cx| {
                                                cx.stop_propagation();
                                                now_sink(
                                                    ACTIONS.message(
                                                        SshUiMessage::TriggerReconnectNow(
                                                            session_id,
                                                        ),
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        Button::new(
                                            "ssh-statusbar-reconnect-cancel",
                                            view.msg(SshKey::StatusCancel),
                                            ct,
                                        )
                                        .variant(ButtonVariant::Ghost)
                                        .size(ControlSize::Xs)
                                        .motion(motion)
                                        .on_click(
                                            move |window, cx| {
                                                cx.stop_propagation();
                                                cancel_sink(
                                                    ACTIONS.message(
                                                        SshUiMessage::CancelSessionReconnect(
                                                            session_id,
                                                        ),
                                                    ),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        ),
                                    ),
                            )
                            .into_any_element(),
                    );
                }
                ReconnectNoticeState::Reconnected { .. } => {
                    let still_fresh = self
                        .ui_state
                        .reconnected_notice_at
                        .get(&session_id)
                        .is_none_or(|ts| ts.elapsed() < std::time::Duration::from_secs(4));
                    if still_fresh {
                        let dismiss_sink = Rc::clone(sink);
                        segments.push(
                            Chip::new(
                                "ssh-statusbar-reconnected-pill",
                                view.msg(SshKey::StatusReconnected),
                                ct,
                            )
                            .tone(Tone::Success)
                            .active(true)
                            .size(ControlSize::Xs)
                            .icon(IconName::Check)
                            .motion(motion)
                            .on_click(move |window, cx| {
                                dismiss_sink(
                                    ACTIONS
                                        .message(SshUiMessage::DismissReconnectNotice(session_id)),
                                    window,
                                    cx,
                                );
                            })
                            .into_any_element(),
                        );
                    }
                }
                ReconnectNoticeState::Cancelled => {
                    let dismiss_sink = Rc::clone(sink);
                    segments.push(
                        Chip::new(
                            "ssh-statusbar-reconnect-cancelled-pill",
                            view.msg(SshKey::StatusReconnectCancelled),
                            ct,
                        )
                        .tone(Tone::Neutral)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(SshUiMessage::DismissReconnectNotice(session_id)),
                                window,
                                cx,
                            );
                        })
                        .into_any_element(),
                    );
                }
                ReconnectNoticeState::GaveUp { .. } => {
                    let dismiss_sink = Rc::clone(sink);
                    segments.push(
                        Chip::new(
                            "ssh-statusbar-reconnect-failed-pill",
                            view.msg(SshKey::StatusReconnectFailed),
                            ct,
                        )
                        .tone(Tone::Danger)
                        .active(true)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            dismiss_sink(
                                ACTIONS.message(SshUiMessage::DismissReconnectNotice(session_id)),
                                window,
                                cx,
                            );
                        })
                        .into_any_element(),
                    );
                }
            }
        }

        let show_reconnect = !actively_reconnecting
            && matches!(
                session.connection_state,
                ConnectionState::Disconnected { .. } | ConnectionState::Failed { .. }
            );
        if show_reconnect {
            let reconnect_sink = Rc::clone(sink);
            segments.push(
                Button::new(
                    "ssh-statusbar-reconnect",
                    view.msg(SshKey::StatusReconnect),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::RefreshCw)
                .motion(motion)
                .on_click(move |window, cx| {
                    reconnect_sink(HostAction::ReconnectSession(session_id), window, cx);
                })
                .into_any_element(),
            );
        }

        if let Ok(active_profile) = SshProfile::from_session_target(&session.target)
            && active_profile.totp.as_ref().is_some_and(|t| t.enabled)
        {
            let totp_sink = Rc::clone(sink);
            let p_arc = Arc::new(active_profile);
            segments.push(
                Button::new("ssh-statusbar-totp", "TOTP", ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::ShieldCheck)
                    .tooltip(view.msg(SshKey::TooltipOpenTotp))
                    .motion(motion)
                    .on_click(move |window, cx| {
                        totp_sink(
                            ACTIONS.message(SshUiMessage::OpenTotpViewer(Arc::clone(&p_arc))),
                            window,
                            cx,
                        );
                    })
                    .into_any_element(),
            );
        }

        segments
    }

    pub(super) fn render_terminal_bar_impl(
        &self,
        dock: TerminalBarDock,
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
    ) -> Vec<AnyElement> {
        if dock != TerminalBarDock::Top || !self.shared.read().active {
            return Vec::new();
        }
        let Some(session) = view.active_session else {
            return Vec::new();
        };
        if session.target.transport_id != SSH_TRANSPORT_ID {
            return Vec::new();
        }
        let mut bars = Vec::new();
        if self.is_session_legacy(session.id, view) {
            let host_label = SshProfile::from_session_target(&session.target)
                .map_or_else(|_| session.title.clone(), |p| p.display_name());
            bars.push(render_legacy_crypto_banner(session.id, &host_label, view));
        }
        if let Some(warnings) = self.ui_state.session_warnings.get(&session.id)
            && let Some(bar) = render_session_warning_bar(session.id, warnings, view, sink)
        {
            bars.push(bar);
        }
        bars
    }
}
