//! Tab alert badges, status bar watch indicators, transient in-app alert toast overlays,
//! and Preferences search metadata for `pawsh.notifications`.
//!
//! Respects `DensityMetrics`, `ui_rem` scaling, all 4 High-Contrast themes, and clean hot-disable.

use crate::alerts::{AlertToastTone, TabAlertIndicator};
use crate::i18n;
use crate::runtime::NotificationsRuntime;
use crate::state::NotificationsMessage;
use crate::{ACTIONS, TAB_NOTIFICATIONS};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::{HostAction, SettingsSearchItem, StatusAlign};
use pawsh_ui::components::{Toast, Tone, TooltipView};
use pawsh_ui::{
    HostActionSink, IconName, PaneOverlayContext, TabSummary, ViewportScaleMetrics,
    WorkspaceRenderView, ui_rem,
};
use std::rc::Rc;

/// Renders the compact tab badge showing fired Silence/Activity alerts or active watch status.
pub(crate) fn render_tab_badge(
    runtime: &NotificationsRuntime,
    tab: &TabSummary,
    view: &WorkspaceRenderView<'_>,
) -> Option<AnyElement> {
    let guard = runtime.state.read();
    if !guard.active {
        return None;
    }
    let indicator =
        guard
            .alerts
            .indicator_for_tab(tab.id, tab.focused_session_id, &guard.config.alerts)?;
    let ct = &view.theme.components;
    let (label, (bg, fg, border_color)) = match indicator {
        TabAlertIndicator::SilenceFired => (
            view.msg(i18n::NotificationsKey::TabBadgeSilent),
            ct.tone_colors(Tone::Warning),
        ),
        TabAlertIndicator::ActivityFired => (
            view.msg(i18n::NotificationsKey::TabBadgeActivity),
            ct.tone_colors(Tone::Accent),
        ),
        TabAlertIndicator::Watching { .. } => (
            view.msg(i18n::NotificationsKey::TabBadgeWatching),
            (
                ct.elevated,
                if ct.high_contrast {
                    ct.text
                } else {
                    ct.text_muted
                },
                ct.border_subtle,
            ),
        ),
    };
    let m = view.density();
    Some(
        div()
            .max_w(ui_rem(84.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .truncate()
            .px(ui_rem(m.controls[0].chip_padding_x.min(5.0)))
            .py(ui_rem(1.0))
            .rounded(ui_rem(ct.radius_xs))
            .border_1()
            .border_color(border_color)
            .bg(bg)
            .text_color(fg)
            .text_size(ui_rem(9.5))
            .font_weight(FontWeight::SEMIBOLD)
            .flex_shrink_0()
            .child(label)
            .into_any_element(),
    )
}

/// Renders the status bar watch pill when the active tab has Silence or Activity alerts armed.
pub(crate) fn render_status_segments(
    runtime: &NotificationsRuntime,
    align: StatusAlign,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if align != StatusAlign::Right {
        return Vec::new();
    }
    let guard = runtime.state.read();
    if !guard.active {
        return Vec::new();
    }
    let Some(active_session) = view.active_session else {
        return Vec::new();
    };
    let Some(status) = guard
        .alerts
        .status_for_session(active_session.id, &guard.config.alerts)
    else {
        return Vec::new();
    };
    drop(guard);

    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let label = match (status.silence_threshold_secs, status.activity_watched) {
        (Some(secs), true) => view.fmt(i18n::NotificationsKey::status_both(secs)),
        (Some(secs), false) => view.fmt(i18n::NotificationsKey::status_silence(secs)),
        (None, true) => view.msg(i18n::NotificationsKey::StatusActivityLabel),
        (None, false) => return Vec::new(),
    };
    let (bg, fg, border_color) = ct.tone_colors(Tone::Accent);
    let click_sink = Rc::clone(sink);
    let seg = div()
        .id("notif-status-watch-segment")
        .px(ui_rem(m.controls[0].padding_x))
        .py(ui_rem(1.0))
        .rounded(ui_rem(ct.radius_xs))
        .border_1()
        .border_color(if ct.high_contrast {
            ct.accent
        } else {
            border_color
        })
        .bg(bg)
        .text_color(fg)
        .text_size(ui_rem(11.0))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|s| s.bg(ct.control_hover))
        .tooltip(TooltipView::for_text(
            view.msg(i18n::NotificationsKey::StatusTooltip),
            ct,
            motion,
        ))
        .on_click(move |_ev, window, cx| {
            click_sink(
                ACTIONS.message(NotificationsMessage::OpenSettingsTab),
                window,
                cx,
            );
        })
        .child(label)
        .into_any_element();
    vec![seg]
}

/// Renders the transient bottom-right in-app toast overlay inside the focused terminal pane.
pub(crate) fn render_pane_overlay(
    runtime: &NotificationsRuntime,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !ctx.is_focused {
        return Vec::new();
    }
    let now_ms = pawsh_core::time::unix_epoch_ms();
    let toast = {
        let guard = runtime.state.read();
        if !guard.active || !guard.config.alerts.show_in_app_toast {
            return Vec::new();
        }
        guard.latest_live_toast(now_ms).cloned()
    };
    let Some(toast) = toast else {
        return Vec::new();
    };

    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let tone = match toast.kind {
        AlertToastTone::Accent => Tone::Accent,
        AlertToastTone::Success => Tone::Success,
        AlertToastTone::Warning => Tone::Warning,
        AlertToastTone::Danger => Tone::Danger,
    };
    let total = toast
        .expires_at_ms
        .saturating_sub(toast.created_at_ms)
        .max(1);
    let remaining = toast.expires_at_ms.saturating_sub(now_ms);
    let progress = (remaining as f32 / total as f32).clamp(0.0, 1.0);
    let inset_right = ctx.scrollbar_inset_px + 12.0;
    let pane_metrics =
        ViewportScaleMetrics::new(ctx.pane_bounds.size, view.viewport_metrics().scale);
    let toast_w = if pane_metrics.viewport_width_px() > 40.0 {
        pane_metrics.clamp_width_px(340.0, 180.0, 340.0, inset_right + 16.0)
    } else {
        pane_metrics.scale.to_px(340.0)
    };
    let dismiss_sink = Rc::clone(sink);
    let toast_id = toast.id;
    let mut toast_comp = Toast::new(
        SharedString::from(format!("notif-alert-toast-{toast_id}")),
        toast.body,
        ct,
    )
    .title(toast.title)
    .tone(tone)
    .full_width(true)
    .progress(progress)
    .close_icon(IconName::Close)
    .motion(motion)
    .on_dismiss(move |window, cx| {
        dismiss_sink(
            ACTIONS.message(NotificationsMessage::DismissAlertToast(toast_id)),
            window,
            cx,
        );
    });

    if let (Some(tab_id), Some(pane_id)) = (toast.tab_id, toast.pane_id)
        && tab_id != view.active_tab
    {
        let jump_sink = Rc::clone(sink);
        toast_comp = toast_comp.action(
            view.msg(i18n::NotificationsKey::ToastJumpAction),
            move |window, cx| {
                jump_sink(
                    ACTIONS.message(NotificationsMessage::DismissAlertToast(toast_id)),
                    window,
                    cx,
                );
                jump_sink(HostAction::FocusSession { tab_id, pane_id }, window, cx);
            },
        );
    }

    vec![
        div()
            .absolute()
            .bottom(px(12.0))
            .right(px(inset_right))
            .w(toast_w)
            .child(toast_comp)
            .into_any_element(),
    ]
}

/// Builds bilingual searchable Settings items for Preferences global search.
pub(crate) fn settings_search_items() -> Vec<SettingsSearchItem> {
    use crate::settings_tab::{SUB_HISTORY, SUB_MONITORING, SUB_PUSH, SUB_TRIGGERS};
    use i18n::NotificationsKey as K;
    vec![
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsEnabledTitle.key())
            .with_anchor(SUB_TRIGGERS)
            .with_section(K::SettingsSectionGeneral.key())
            .with_keywords([
                K::SettingsFocusScopeTitle.key(),
                K::SettingsFocusScopeUnfocusedOrTab.key(),
                K::SettingsFocusScopeUnfocusedWindow.key(),
                K::SettingsFocusScopeAlways.key(),
                K::SettingsStatusFilterTitle.key(),
                K::SettingsMinDurationTitle.key(),
                "toast",
                "desktop notification",
            ]),
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsSectionAlerts.key())
            .with_anchor(SUB_MONITORING)
            .with_keywords([
                K::SettingsSilenceThresholdTitle.key(),
                K::SettingsActivityGlobalTitle.key(),
                K::SettingsActivityCooldownTitle.key(),
                K::SettingsInAppToastTitle.key(),
                "silence",
                "activity",
                "watch",
            ]),
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsSectionPush.key())
            .with_anchor(SUB_PUSH)
            .with_keywords([
                K::SettingsPushChannelNtfy.key(),
                K::SettingsPushChannelWebhook.key(),
                K::SettingsPushChannelSlack.key(),
                K::SettingsPushChannelTelegram.key(),
                K::SettingsPushOnCommandTitle.key(),
                K::SettingsPushOnTriggerTitle.key(),
                K::SettingsPushOnSilenceTitle.key(),
                K::SettingsPushOnActivityTitle.key(),
                "ntfy",
                "webhook",
                "slack",
                "telegram",
                "remote push",
                "keychain",
            ]),
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsOscEnabledTitle.key())
            .with_anchor(SUB_TRIGGERS)
            .with_section(K::SettingsSectionOsc.key())
            .with_keywords([
                K::SettingsOscMinUrgencyTitle.key(),
                K::SettingsOscUrgencyLow.key(),
                K::SettingsOscUrgencyNormal.key(),
                K::SettingsOscUrgencyCritical.key(),
                K::SettingsOscCriticalAlwaysTitle.key(),
                K::SettingsOscCooldownTitle.key(),
                "osc 9",
                "osc 99",
                "osc 777",
            ]),
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsBellTitle.key())
            .with_anchor(SUB_TRIGGERS)
            .with_section(K::SettingsSectionContent.key())
            .with_description(K::SettingsBellSubtitle.key())
            .with_keywords([
                K::SettingsIncludeCmdTitle.key(),
                K::SettingsIncludeExitTitle.key(),
            ]),
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsSectionFilters.key())
            .with_anchor(SUB_TRIGGERS)
            .with_keywords([K::SettingsIgnoredPlaceholder.key()]),
        SettingsSearchItem::new(TAB_NOTIFICATIONS, K::SettingsSectionHistory.key())
            .with_anchor(SUB_HISTORY)
            .with_keywords([
                K::SettingsHistoryClear.key(),
                K::SettingsTestButton.key(),
                "history",
                "log",
            ]),
    ]
}
