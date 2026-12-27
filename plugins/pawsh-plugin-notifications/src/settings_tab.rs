//! Preferences tab for `pawsh.notifications`: command completion rules, silence & background
//! activity alerts, keychain-backed remote push channels (`ntfy`, `Webhook`, `Slack`, `Telegram`),
//! OSC 9/99/777 terminal protocol settings, content/BEL toggles, ignored commands input,
//! in-app notification history list, OSC 133 link, and test button.

use crate::PLUGIN_ID;
use crate::alerts::{ACTIVITY_COOLDOWN_PRESETS_SECS, SILENCE_THRESHOLD_PRESETS_SECS};
use crate::i18n::NotificationsKey;
use crate::push_settings::{NotificationFormInputs, render_remote_push_section};
use crate::state::{
    DURATION_PRESETS_SECS, NotificationHistoryEntry, NotificationHistoryKind,
    NotificationInputField, NotificationsMessage, NotificationsState, NotifyFocusScope,
    NotifyStatusFilter, OSC_COOLDOWN_PRESETS_MS, urgency_from_index, urgency_index,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_plugin_api::{NotificationUrgency, PluginActions, TerminalNotificationSource};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, Elevation, EmptyState,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow, SettingsGroup,
    TextInput, ToggleRow, Tone, TooltipView,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch_msg(
    sink: &HostActionSink,
    msg: NotificationsMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

fn format_duration_preset_label(secs: u32) -> String {
    if secs == 0 {
        "0s".to_string()
    } else if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m", secs / 60)
    }
}

fn format_cooldown_preset_label(ms: u64) -> String {
    if ms == 0 {
        "0s".to_string()
    } else if ms.is_multiple_of(1_000) {
        format!("{}s", ms / 1_000)
    } else {
        let secs = ms / 1_000;
        let tenths = (ms % 1_000) / 100;
        format!("{secs}.{tenths}s")
    }
}

fn render_history_row(
    entry: &NotificationHistoryEntry,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let muted_color = if ct.high_contrast {
        ct.text
    } else {
        ct.text_muted
    };

    let (source_label, source_tone, urgency_badge) = match &entry.kind {
        NotificationHistoryKind::CommandFinished { exit_code, .. } => {
            let tone = if matches!(exit_code, Some(c) if *c != 0) {
                Tone::Danger
            } else {
                Tone::Success
            };
            (
                view.msg(NotificationsKey::SettingsHistorySourceCmd),
                tone,
                None,
            )
        }
        NotificationHistoryKind::TerminalBell => (
            view.msg(NotificationsKey::SettingsHistorySourceBell),
            Tone::Warning,
            None,
        ),
        NotificationHistoryKind::TerminalOsc {
            source, urgency, ..
        } => {
            let src_key = match source {
                TerminalNotificationSource::Osc9 => NotificationsKey::SettingsHistorySourceOsc9,
                TerminalNotificationSource::Osc99 => NotificationsKey::SettingsHistorySourceOsc99,
                TerminalNotificationSource::Osc777 => NotificationsKey::SettingsHistorySourceOsc777,
            };
            let (urg_key, urg_tone) = match urgency {
                NotificationUrgency::Low => {
                    (NotificationsKey::SettingsOscUrgencyLow, Tone::Neutral)
                }
                NotificationUrgency::Normal => {
                    (NotificationsKey::SettingsOscUrgencyNormal, Tone::Accent)
                }
                NotificationUrgency::Critical => {
                    (NotificationsKey::SettingsOscUrgencyCritical, Tone::Danger)
                }
            };
            (
                view.msg(src_key),
                Tone::Accent,
                Some((view.msg(urg_key), urg_tone)),
            )
        }
        NotificationHistoryKind::SilenceAlert { .. } => (
            view.msg(NotificationsKey::SettingsHistorySourceSilence),
            Tone::Warning,
            None,
        ),
        NotificationHistoryKind::ActivityAlert => (
            view.msg(NotificationsKey::SettingsHistorySourceActivity),
            Tone::Accent,
            None,
        ),
        NotificationHistoryKind::TriggerMatch => (
            view.msg(NotificationsKey::SettingsHistorySourceTrigger),
            Tone::Accent,
            None,
        ),
        NotificationHistoryKind::Test => (
            view.msg(NotificationsKey::SettingsHistorySourceTest),
            Tone::Neutral,
            None,
        ),
    };

    let mut badges = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0()
        .child(
            Badge::new(source_label, ct)
                .tone(source_tone)
                .size(ControlSize::Xs),
        );
    if let Some((urg_label, urg_tone)) = urgency_badge {
        badges = badges.child(
            Badge::new(urg_label, ct)
                .tone(urg_tone)
                .size(ControlSize::Xs),
        );
    }

    let top_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .whitespace_nowrap()
                .truncate()
                .child(entry.title.clone()),
        )
        .child(badges);

    let mut row = div()
        .id(("notif-history-row", entry.seq))
        .w_full()
        .px(ui_rem(m.list_row_px.min(8.0)))
        .py(ui_rem(m.list_row_py.min(6.0)))
        .rounded(ui_rem(ct.radius_sm))
        .flex()
        .flex_col()
        .gap(ui_rem(m.list_row_text_gap))
        .child(top_row)
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(muted_color)
                .whitespace_nowrap()
                .truncate()
                .child(entry.body.clone()),
        );

    if let (Some(tab_id), Some(pane_id)) = (entry.tab_id, entry.pane_id) {
        let focus_sink = Rc::clone(sink);
        row = row
            .cursor_pointer()
            .hover(|s| s.bg(ct.control_hover))
            .tooltip(TooltipView::for_text(
                view.msg(NotificationsKey::SettingsHistoryFocusTooltip),
                ct,
                motion,
            ))
            .on_click(move |_ev, window, cx| {
                focus_sink(
                    ACTIONS.message(NotificationsMessage::FocusHistoryTarget { tab_id, pane_id }),
                    window,
                    cx,
                );
            });
    }

    row.into_any_element()
}

fn render_alerts_section(
    state: &NotificationsState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let alerts_cfg = &state.config.alerts;

    let watched_count = state.alerts.watched_session_count();
    let mut header = SectionHeader::new(view.msg(NotificationsKey::SettingsSectionAlerts), ct)
        .icon(IconName::Activity);
    if watched_count > 0 {
        header = header.trailing_element(
            Badge::new(
                view.fmt(NotificationsKey::settings_alerts_active_count(
                    watched_count,
                )),
                ct,
            )
            .tone(Tone::Accent)
            .size(ControlSize::Xs),
        );
    }

    let active_sil_idx = SILENCE_THRESHOLD_PRESETS_SECS
        .iter()
        .position(|&s| s == alerts_cfg.silence_threshold_secs)
        .unwrap_or_else(|| {
            SILENCE_THRESHOLD_PRESETS_SECS
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| s.abs_diff(alerts_cfg.silence_threshold_secs))
                .map_or(1, |(i, _)| i)
        });
    let sil_items: Vec<_> = SILENCE_THRESHOLD_PRESETS_SECS
        .iter()
        .map(|&secs| SegmentedItem::new(format_duration_preset_label(secs)))
        .collect();
    let sil_sink = Rc::clone(sink);
    let silence_control =
        SegmentedControl::new("notif-silence-threshold-seg", sil_items, active_sil_idx, ct)
            .size(ControlSize::Sm)
            .pill_style(SegmentedPillStyle::Elevated)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&secs) = SILENCE_THRESHOLD_PRESETS_SECS.get(idx) {
                    sil_sink(
                        ACTIONS.message(NotificationsMessage::SetSilenceThresholdSecs(secs)),
                        window,
                        cx,
                    );
                }
            });

    let active_act_cd_idx = ACTIVITY_COOLDOWN_PRESETS_SECS
        .iter()
        .position(|&s| s == alerts_cfg.activity_cooldown_secs)
        .unwrap_or_else(|| {
            ACTIVITY_COOLDOWN_PRESETS_SECS
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| s.abs_diff(alerts_cfg.activity_cooldown_secs))
                .map_or(1, |(i, _)| i)
        });
    let act_cd_items: Vec<_> = ACTIVITY_COOLDOWN_PRESETS_SECS
        .iter()
        .map(|&secs| SegmentedItem::new(format_duration_preset_label(secs)))
        .collect();
    let act_cd_sink = Rc::clone(sink);
    let act_cd_control = SegmentedControl::new(
        "notif-activity-cooldown-seg",
        act_cd_items,
        active_act_cd_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&secs) = ACTIVITY_COOLDOWN_PRESETS_SECS.get(idx) {
            act_cd_sink(
                ACTIONS.message(NotificationsMessage::SetActivityCooldownSecs(secs)),
                window,
                cx,
            );
        }
    });

    let has_active_session = view.active_session.is_some() || state.active_session.is_some();
    let silence_toggle_msg = view.active_session.map_or(
        NotificationsMessage::ToggleCurrentTabSilenceWatch,
        |active| NotificationsMessage::ToggleSessionSilenceWatch(active.id),
    );
    let activity_toggle_msg = view.active_session.map_or(
        NotificationsMessage::ToggleCurrentTabActivityWatch,
        |active| NotificationsMessage::ToggleSessionActivityWatch(active.id),
    );
    let quick_actions = div()
        .w_full()
        .px(ui_rem(m.row_pad_x))
        .py(ui_rem(m.row_pad_y))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(m.input_gap))
        .child(
            Button::new(
                "notif-toggle-current-silence",
                view.msg(NotificationsKey::SettingsAlertsToggleCurrentSilence),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Pause)
            .disabled(!has_active_session)
            .motion(motion)
            .on_click(dispatch_msg(sink, silence_toggle_msg)),
        )
        .child(
            Button::new(
                "notif-toggle-current-activity",
                view.msg(NotificationsKey::SettingsAlertsToggleCurrentActivity),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Xs)
            .icon(IconName::Activity)
            .disabled(!has_active_session)
            .motion(motion)
            .on_click(dispatch_msg(sink, activity_toggle_msg)),
        );

    let group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "notif-silence-threshold-row",
                view.msg(NotificationsKey::SettingsSilenceThresholdTitle),
                ct,
            )
            .subtitle(view.msg(NotificationsKey::SettingsSilenceThresholdSubtitle))
            .stacked(true)
            .control(silence_control)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "notif-activity-global",
                view.msg(NotificationsKey::SettingsActivityGlobalTitle),
                alerts_cfg.activity_watch_all_tabs,
                ct,
            )
            .subtitle(view.msg(NotificationsKey::SettingsActivityGlobalSubtitle))
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetActivityWatchAllTabs(!alerts_cfg.activity_watch_all_tabs),
            )),
        )
        .child(
            SettingRow::new(
                "notif-activity-cooldown-row",
                view.msg(NotificationsKey::SettingsActivityCooldownTitle),
                ct,
            )
            .stacked(true)
            .control(act_cd_control)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "notif-alerts-in-app-toast",
                view.msg(NotificationsKey::SettingsInAppToastTitle),
                alerts_cfg.show_in_app_toast,
                ct,
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetShowInAppToast(!alerts_cfg.show_in_app_toast),
            )),
        )
        .child(quick_actions);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap.max(8.0)))
        .child(header)
        .child(group)
        .into_any_element()
}

/// Renders the `Notifications` Preferences tab.
pub fn render_settings_tab(
    state: &NotificationsState,
    inputs: &NotificationFormInputs,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let m = view.density();
    let motion = view.effective_motion();
    let cfg = &state.config;
    let child_disabled = !cfg.enabled;
    let osc_disabled = child_disabled || !cfg.notify_on_terminal_osc;

    // 1. Focus scope segmented control
    let focus_items = vec![
        SegmentedItem::new(view.msg(NotificationsKey::SettingsFocusScopeUnfocusedOrTab)),
        SegmentedItem::new(view.msg(NotificationsKey::SettingsFocusScopeUnfocusedWindow)),
        SegmentedItem::new(view.msg(NotificationsKey::SettingsFocusScopeAlways)),
    ];
    let focus_sink = Rc::clone(sink);
    let focus_control = SegmentedControl::new(
        "notif-focus-scope-seg",
        focus_items,
        cfg.focus_scope.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(child_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(scope) = NotifyFocusScope::from_index(idx) {
            focus_sink(
                ACTIONS.message(NotificationsMessage::SetFocusScope(scope)),
                window,
                cx,
            );
        }
    });

    // 2. Exit status filter segmented control
    let status_items = vec![
        SegmentedItem::new(view.msg(NotificationsKey::SettingsStatusFilterAll)),
        SegmentedItem::new(view.msg(NotificationsKey::SettingsStatusFilterFailed)),
        SegmentedItem::new(view.msg(NotificationsKey::SettingsStatusFilterSucceeded)),
    ];
    let status_sink = Rc::clone(sink);
    let status_control = SegmentedControl::new(
        "notif-status-filter-seg",
        status_items,
        cfg.status_filter.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(child_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(filter) = NotifyStatusFilter::from_index(idx) {
            status_sink(
                ACTIONS.message(NotificationsMessage::SetStatusFilter(filter)),
                window,
                cx,
            );
        }
    });

    // 3. Minimum duration threshold segmented presets (`0s / 3s / 5s / 10s / 30s / 60s`)
    let active_dur_idx = DURATION_PRESETS_SECS
        .iter()
        .position(|&s| s == cfg.min_duration_secs)
        .unwrap_or_else(|| {
            DURATION_PRESETS_SECS
                .iter()
                .enumerate()
                .min_by_key(|(_, s)| s.abs_diff(cfg.min_duration_secs))
                .map_or(1, |(i, _)| i)
        });
    let dur_items: Vec<_> = DURATION_PRESETS_SECS
        .iter()
        .map(|&secs| SegmentedItem::new(format_duration_preset_label(secs)))
        .collect();
    let dur_sink = Rc::clone(sink);
    let dur_control =
        SegmentedControl::new("notif-min-duration-seg", dur_items, active_dur_idx, ct)
            .size(ControlSize::Sm)
            .pill_style(SegmentedPillStyle::Elevated)
            .disabled(child_disabled)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&secs) = DURATION_PRESETS_SECS.get(idx) {
                    dur_sink(
                        ACTIONS.message(NotificationsMessage::SetMinDurationSecs(secs)),
                        window,
                        cx,
                    );
                }
            });

    // 4. OSC 9 / 99 / 777 urgency & cooldown controls
    let urgency_items = vec![
        SegmentedItem::new(view.msg(NotificationsKey::SettingsOscUrgencyLow)),
        SegmentedItem::new(view.msg(NotificationsKey::SettingsOscUrgencyNormal)),
        SegmentedItem::new(view.msg(NotificationsKey::SettingsOscUrgencyCritical)),
    ];
    let urgency_sink = Rc::clone(sink);
    let urgency_control = SegmentedControl::new(
        "notif-osc-urgency-seg",
        urgency_items,
        urgency_index(cfg.min_osc_urgency),
        ct,
    )
    .size(ControlSize::Sm)
    .compact()
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(osc_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(urg) = urgency_from_index(idx) {
            urgency_sink(
                ACTIONS.message(NotificationsMessage::SetMinOscUrgency(urg)),
                window,
                cx,
            );
        }
    });

    let active_cd_idx = OSC_COOLDOWN_PRESETS_MS
        .iter()
        .position(|&ms| ms == cfg.osc_cooldown_ms)
        .unwrap_or_else(|| {
            OSC_COOLDOWN_PRESETS_MS
                .iter()
                .enumerate()
                .min_by_key(|(_, ms)| ms.abs_diff(cfg.osc_cooldown_ms))
                .map_or(1, |(i, _)| i)
        });
    let cd_items: Vec<_> = OSC_COOLDOWN_PRESETS_MS
        .iter()
        .map(|&ms| SegmentedItem::new(format_cooldown_preset_label(ms)))
        .collect();
    let cd_sink = Rc::clone(sink);
    let cd_control = SegmentedControl::new("notif-osc-cooldown-seg", cd_items, active_cd_idx, ct)
        .size(ControlSize::Sm)
        .pill_style(SegmentedPillStyle::Elevated)
        .disabled(osc_disabled)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&ms) = OSC_COOLDOWN_PRESETS_MS.get(idx) {
                cd_sink(
                    ACTIONS.message(NotificationsMessage::SetOscCooldownMs(ms)),
                    window,
                    cx,
                );
            }
        });

    let osc_card = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "notif-osc-enabled",
                view.msg(NotificationsKey::SettingsOscEnabledTitle),
                cfg.notify_on_terminal_osc,
                ct,
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetNotifyOnTerminalOsc(!cfg.notify_on_terminal_osc),
            )),
        )
        .child(
            SettingRow::new(
                "notif-osc-urgency-row",
                view.msg(NotificationsKey::SettingsOscMinUrgencyTitle),
                ct,
            )
            .indent(true)
            .disabled(osc_disabled)
            .control(urgency_control)
            .motion(motion),
        )
        .child(
            ToggleRow::new(
                "notif-osc-critical-always",
                view.msg(NotificationsKey::SettingsOscCriticalAlwaysTitle),
                cfg.critical_always_notify,
                ct,
            )
            .subtitle(view.msg(NotificationsKey::SettingsOscCriticalAlwaysSubtitle))
            .indent(true)
            .disabled(osc_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetCriticalAlwaysNotify(!cfg.critical_always_notify),
            )),
        )
        .child(
            SettingRow::new(
                "notif-osc-cooldown-row",
                view.msg(NotificationsKey::SettingsOscCooldownTitle),
                ct,
            )
            .indent(true)
            .stacked(true)
            .disabled(osc_disabled)
            .control(cd_control)
            .motion(motion),
        );

    // 5. Ignored commands CSV text input
    let ignored_focused = inputs.focused == Some(NotificationInputField::IgnoredCommands);
    let sel_sink = Rc::clone(sink);
    let ignored_input =
        TextInput::from_state("notif-ignored-commands-input", &inputs.ignored_commands, ct)
            .placeholder(view.msg(NotificationsKey::SettingsIgnoredPlaceholder))
            .focused(ignored_focused && !child_disabled)
            .disabled(child_disabled)
            .monospace(true)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .motion(motion)
            .on_focus(dispatch_msg(
                sink,
                NotificationsMessage::FocusField(Some(NotificationInputField::IgnoredCommands)),
            ))
            .on_clear(dispatch_msg(
                sink,
                NotificationsMessage::ClearField(NotificationInputField::IgnoredCommands),
            ))
            .on_selection_change(move |anchor, cursor, window, cx| {
                sel_sink(
                    ACTIONS.message(NotificationsMessage::SetFieldSelection {
                        field: NotificationInputField::IgnoredCommands,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            });

    let trigger_card = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "notif-focus-scope-row",
                view.msg(NotificationsKey::SettingsFocusScopeTitle),
                ct,
            )
            .stacked(true)
            .disabled(child_disabled)
            .control(focus_control)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "notif-status-filter-row",
                view.msg(NotificationsKey::SettingsStatusFilterTitle),
                ct,
            )
            .stacked(true)
            .disabled(child_disabled)
            .control(status_control)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "notif-min-duration-row",
                view.msg(NotificationsKey::SettingsMinDurationTitle),
                ct,
            )
            .stacked(true)
            .disabled(child_disabled)
            .control(dur_control)
            .motion(motion),
        );

    let mut osc133_banner = Banner::new(
        "notif-osc133-banner",
        view.msg(NotificationsKey::SettingsOsc133Hint),
        ct,
    )
    .tone(Tone::Accent)
    .icon(IconName::SquareTerminal)
    .motion(motion);
    if view.is_plugin_active("pawsh.command_blocks") {
        osc133_banner = osc133_banner.action(
            view.msg(NotificationsKey::SettingsOpenCommandBlocks),
            dispatch_msg(sink, NotificationsMessage::OpenCommandBlocksSettings),
        );
    }

    let mut general_header =
        SectionHeader::new(view.msg(NotificationsKey::SettingsSectionGeneral), ct)
            .icon(IconName::Bell);
    if state.total_sent > 0 || state.test_sent_feedback {
        let mut header_badges = div().flex().items_center().flex_wrap().gap(ui_rem(6.0));
        if state.total_sent > 0 {
            header_badges = header_badges.child(
                Badge::new(
                    view.fmt(NotificationsKey::settings_sent_count(state.total_sent)),
                    ct,
                )
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
            );
        }
        if state.test_sent_feedback {
            header_badges = header_badges.child(
                Badge::new(view.msg(NotificationsKey::SettingsTestSent), ct)
                    .tone(Tone::Success)
                    .icon(IconName::Check)
                    .size(ControlSize::Xs),
            );
        }
        general_header = general_header.trailing_element(header_badges);
    }

    // 6. In-app Notification History section
    let mut history_header =
        SectionHeader::new(view.msg(NotificationsKey::SettingsSectionHistory), ct)
            .icon(IconName::History);
    if !state.history.is_empty() {
        history_header = history_header.trailing_element(
            div()
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(
                        view.fmt(NotificationsKey::settings_history_count(
                            state.history.len(),
                        )),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                )
                .child(
                    Button::new(
                        "notif-history-clear",
                        view.msg(NotificationsKey::SettingsHistoryClear),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Xs)
                    .icon(IconName::Trash)
                    .motion(motion)
                    .on_click(dispatch_msg(sink, NotificationsMessage::ClearHistory)),
                ),
        );
    }

    let history_card = if state.history.is_empty() {
        Card::new(ct)
            .padding(m.card_pad.min(8.0))
            .elevation(Elevation::Flat)
            .motion(motion)
            .child(
                EmptyState::new(view.msg(NotificationsKey::SettingsHistoryEmptyTitle), ct)
                    .icon(IconName::Bell)
                    .motion(motion),
            )
    } else {
        let mut list = div().w_full().flex().flex_col().gap(ui_rem(2.0));
        for (idx, entry) in state.history.iter().take(12).enumerate() {
            if idx > 0 {
                list = list.child(Divider::horizontal(ct).margin(1.0));
            }
            list = list.child(render_history_row(entry, view, sink));
        }
        Card::new(ct)
            .padding(m.card_pad.min(8.0))
            .elevation(Elevation::Flat)
            .motion(motion)
            .child(list)
    };

    let footer_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(ui_rem(m.input_gap.max(8.0)))
        .child(
            Button::new(
                "notif-send-test",
                view.msg(NotificationsKey::SettingsTestButton),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Bell)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                NotificationsMessage::SendTestNotification,
            )),
        )
        .child(
            Button::new(
                "notif-reset-defaults",
                view.msg(NotificationsKey::SettingsReset),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(motion)
            .on_click(dispatch_msg(sink, NotificationsMessage::ResetDefaults)),
        );

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(m.form_field_gap.max(8.0)))
        .child(general_header)
        .child(
            SettingsGroup::new(ct).motion(motion).child(
                ToggleRow::new(
                    "notif-enabled",
                    view.msg(NotificationsKey::SettingsEnabledTitle),
                    cfg.enabled,
                    ct,
                )
                .motion(motion)
                .on_toggle(dispatch_msg(
                    sink,
                    NotificationsMessage::SetEnabled(!cfg.enabled),
                )),
            ),
        )
        .child(osc133_banner)
        .child(
            SectionHeader::new(view.msg(NotificationsKey::SettingsSectionTriggers), ct)
                .icon(IconName::Sliders),
        )
        .child(trigger_card)
        .child(Divider::horizontal(ct))
        .child(render_alerts_section(state, view, sink))
        .child(Divider::horizontal(ct))
        .child(render_remote_push_section(state, inputs, view, sink))
        .child(Divider::horizontal(ct))
        .child(
            SectionHeader::new(view.msg(NotificationsKey::SettingsSectionOsc), ct)
                .icon(IconName::Zap),
        )
        .child(osc_card)
        .child(
            SectionHeader::new(view.msg(NotificationsKey::SettingsSectionContent), ct)
                .icon(IconName::Terminal),
        )
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "notif-include-cmd",
                        view.msg(NotificationsKey::SettingsIncludeCmdTitle),
                        cfg.include_command_text,
                        ct,
                    )
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        NotificationsMessage::SetIncludeCommandText(!cfg.include_command_text),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "notif-include-exit",
                        view.msg(NotificationsKey::SettingsIncludeExitTitle),
                        cfg.include_exit_code,
                        ct,
                    )
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        NotificationsMessage::SetIncludeExitCode(!cfg.include_exit_code),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "notif-bell",
                        view.msg(NotificationsKey::SettingsBellTitle),
                        cfg.notify_on_bell,
                        ct,
                    )
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        NotificationsMessage::SetNotifyOnBell(!cfg.notify_on_bell),
                    )),
                ),
        )
        .child(
            SectionHeader::new(view.msg(NotificationsKey::SettingsSectionFilters), ct)
                .icon(IconName::Filter),
        )
        .child(ignored_input)
        .child(Divider::horizontal(ct))
        .child(history_header)
        .child(history_card)
        .child(Divider::horizontal(ct))
        .child(footer_row)
        .into_any_element()
}
