//! Preferences tab for `pawsh.notifications`: trigger rules, minimum duration selector,
//! exit status filter, OSC 9/99/777 terminal protocol settings, content/BEL toggles,
//! ignored commands input, in-app notification history list, OSC 133 link, and test button.

use crate::state::{
    DURATION_PRESETS_SECS, NotificationHistoryEntry, NotificationHistoryKind, NotificationsMessage,
    NotificationsState, NotifyFocusScope, NotifyStatusFilter, OSC_COOLDOWN_PRESETS_MS,
    urgency_from_index, urgency_index,
};
use crate::{ICON_BELL_ASSET_PATH, PLUGIN_ID};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::{HostAction, NotificationUrgency, TerminalNotificationSource};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, Elevation, EmptyState,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, TextEditState, TextInput,
    ToggleRow, Tone, TooltipView,
};
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: NotificationsMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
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
    let motion = view.effective_motion();

    let (source_label, source_tone, urgency_badge) = match &entry.kind {
        NotificationHistoryKind::CommandFinished { exit_code, .. } => {
            let tone = if matches!(exit_code, Some(c) if *c != 0) {
                Tone::Danger
            } else {
                Tone::Success
            };
            (
                view.t("notifications.settings.history.source.cmd")
                    .into_owned(),
                tone,
                None,
            )
        }
        NotificationHistoryKind::TerminalBell => (
            view.t("notifications.settings.history.source.bell")
                .into_owned(),
            Tone::Warning,
            None,
        ),
        NotificationHistoryKind::TerminalOsc {
            source, urgency, ..
        } => {
            let src_key = match source {
                TerminalNotificationSource::Osc9 => "notifications.settings.history.source.osc9",
                TerminalNotificationSource::Osc99 => "notifications.settings.history.source.osc99",
                TerminalNotificationSource::Osc777 => {
                    "notifications.settings.history.source.osc777"
                }
            };
            let (urg_key, urg_tone) = match urgency {
                NotificationUrgency::Low => {
                    ("notifications.settings.osc.urgency.low", Tone::Neutral)
                }
                NotificationUrgency::Normal => {
                    ("notifications.settings.osc.urgency.normal", Tone::Accent)
                }
                NotificationUrgency::Critical => {
                    ("notifications.settings.osc.urgency.critical", Tone::Danger)
                }
            };
            (
                view.t(src_key).into_owned(),
                Tone::Accent,
                Some((view.t(urg_key).into_owned(), urg_tone)),
            )
        }
        NotificationHistoryKind::Test => (
            view.t("notifications.settings.history.source.test")
                .into_owned(),
            Tone::Neutral,
            None,
        ),
    };

    let mut badges = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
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
        .gap(px(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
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
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(ct.radius_sm))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(top_row)
        .child(
            div()
                .w_full()
                .text_size(px(11.0))
                .text_color(ct.text_muted)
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
                view.t("notifications.settings.history.focus_tooltip")
                    .into_owned(),
                ct,
                motion,
            ))
            .on_click(move |_ev, window, cx| {
                focus_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        NotificationsMessage::FocusHistoryTarget { tab_id, pane_id },
                    ),
                    window,
                    cx,
                );
            });
    }

    row.into_any_element()
}

/// Renders the `Notifications` Preferences tab.
pub fn render_settings_tab(
    state: &NotificationsState,
    ignored_edit: &TextEditState,
    ignored_focused: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;
    let child_disabled = !cfg.enabled;
    let osc_disabled = child_disabled || !cfg.notify_on_terminal_osc;

    // 1. Focus scope segmented control
    let focus_items = vec![
        SegmentedItem::new(
            view.t("notifications.settings.focus_scope.unfocused_or_tab")
                .into_owned(),
        ),
        SegmentedItem::new(
            view.t("notifications.settings.focus_scope.unfocused_window")
                .into_owned(),
        ),
        SegmentedItem::new(
            view.t("notifications.settings.focus_scope.always")
                .into_owned(),
        ),
    ];
    let focus_sink = Rc::clone(sink);
    let focus_control = SegmentedControl::new(
        "notif-focus-scope-seg",
        focus_items,
        cfg.focus_scope.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(child_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(scope) = NotifyFocusScope::from_index(idx) {
            focus_sink(
                HostAction::plugin_message(PLUGIN_ID, NotificationsMessage::SetFocusScope(scope)),
                window,
                cx,
            );
        }
    });

    // 2. Exit status filter segmented control
    let status_items = vec![
        SegmentedItem::new(
            view.t("notifications.settings.status_filter.all")
                .into_owned(),
        ),
        SegmentedItem::new(
            view.t("notifications.settings.status_filter.failed")
                .into_owned(),
        ),
        SegmentedItem::new(
            view.t("notifications.settings.status_filter.succeeded")
                .into_owned(),
        ),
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
                HostAction::plugin_message(
                    PLUGIN_ID,
                    NotificationsMessage::SetStatusFilter(filter),
                ),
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
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            NotificationsMessage::SetMinDurationSecs(secs),
                        ),
                        window,
                        cx,
                    );
                }
            });

    // 4. OSC 9 / 99 / 777 urgency & cooldown controls
    let urgency_items = vec![
        SegmentedItem::new(
            view.t("notifications.settings.osc.urgency.low")
                .into_owned(),
        ),
        SegmentedItem::new(
            view.t("notifications.settings.osc.urgency.normal")
                .into_owned(),
        ),
        SegmentedItem::new(
            view.t("notifications.settings.osc.urgency.critical")
                .into_owned(),
        ),
    ];
    let urgency_sink = Rc::clone(sink);
    let urgency_control = SegmentedControl::new(
        "notif-osc-urgency-seg",
        urgency_items,
        urgency_index(cfg.min_osc_urgency),
        ct,
    )
    .size(ControlSize::Sm)
    .pill_style(SegmentedPillStyle::Elevated)
    .disabled(osc_disabled)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(urg) = urgency_from_index(idx) {
            urgency_sink(
                HostAction::plugin_message(PLUGIN_ID, NotificationsMessage::SetMinOscUrgency(urg)),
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
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        NotificationsMessage::SetOscCooldownMs(ms),
                    ),
                    window,
                    cx,
                );
            }
        });

    let osc_card = Card::new(ct)
        .padding(12.0)
        .gap(10.0)
        .elevation(Elevation::Control)
        .motion(motion)
        .child(
            ToggleRow::new(
                "notif-osc-enabled",
                view.t("notifications.settings.osc.enabled.title")
                    .into_owned(),
                cfg.notify_on_terminal_osc,
                ct,
            )
            .subtitle(
                view.t("notifications.settings.osc.enabled.subtitle")
                    .into_owned(),
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetNotifyOnTerminalOsc(!cfg.notify_on_terminal_osc),
            )),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(
                            view.t("notifications.settings.osc.min_urgency.title")
                                .into_owned(),
                        ),
                )
                .child(
                    div().text_size(px(11.0)).text_color(ct.text_muted).child(
                        view.t("notifications.settings.osc.min_urgency.subtitle")
                            .into_owned(),
                    ),
                )
                .child(div().w_full().pt(px(2.0)).child(urgency_control)),
        )
        .child(Divider::horizontal(ct))
        .child(
            ToggleRow::new(
                "notif-osc-critical-always",
                view.t("notifications.settings.osc.critical_always.title")
                    .into_owned(),
                cfg.critical_always_notify,
                ct,
            )
            .subtitle(
                view.t("notifications.settings.osc.critical_always.subtitle")
                    .into_owned(),
            )
            .disabled(osc_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetCriticalAlwaysNotify(!cfg.critical_always_notify),
            )),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(
                            view.t("notifications.settings.osc.cooldown.title")
                                .into_owned(),
                        ),
                )
                .child(
                    div().text_size(px(11.0)).text_color(ct.text_muted).child(
                        view.t("notifications.settings.osc.cooldown.subtitle")
                            .into_owned(),
                    ),
                )
                .child(div().w_full().pt(px(2.0)).child(cd_control)),
        );

    // 5. Ignored commands CSV text input
    let sel_sink = Rc::clone(sink);
    let ignored_input = TextInput::from_state("notif-ignored-commands-input", ignored_edit, ct)
        .placeholder(
            view.t("notifications.settings.ignored.placeholder")
                .into_owned(),
        )
        .focused(ignored_focused && !child_disabled)
        .disabled(child_disabled)
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .motion(motion)
        .on_focus(dispatch_msg(
            sink,
            NotificationsMessage::FocusIgnoredInput(true),
        ))
        .on_clear(dispatch_msg(sink, NotificationsMessage::ClearIgnoredInput))
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    NotificationsMessage::SetIgnoredSelection { anchor, cursor },
                ),
                window,
                cx,
            );
        });

    let trigger_card = Card::new(ct)
        .padding(12.0)
        .gap(12.0)
        .elevation(Elevation::Control)
        .motion(motion)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(
                            view.t("notifications.settings.focus_scope.title")
                                .into_owned(),
                        ),
                )
                .child(
                    div().text_size(px(11.0)).text_color(ct.text_muted).child(
                        view.t("notifications.settings.focus_scope.subtitle")
                            .into_owned(),
                    ),
                )
                .child(div().w_full().pt(px(2.0)).child(focus_control)),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(
                            view.t("notifications.settings.status_filter.title")
                                .into_owned(),
                        ),
                )
                .child(
                    div().text_size(px(11.0)).text_color(ct.text_muted).child(
                        view.t("notifications.settings.status_filter.subtitle")
                            .into_owned(),
                    ),
                )
                .child(div().w_full().pt(px(2.0)).child(status_control)),
        )
        .child(Divider::horizontal(ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text)
                        .child(
                            view.t("notifications.settings.min_duration.title")
                                .into_owned(),
                        ),
                )
                .child(
                    div().text_size(px(11.0)).text_color(ct.text_muted).child(
                        view.t("notifications.settings.min_duration.subtitle")
                            .into_owned(),
                    ),
                )
                .child(div().w_full().pt(px(2.0)).child(dur_control)),
        );

    let osc133_banner = Banner::new(
        "notif-osc133-banner",
        view.t("notifications.settings.osc133_hint").into_owned(),
        ct,
    )
    .tone(Tone::Accent)
    .icon(IconName::Terminal)
    .motion(motion)
    .action(
        view.t("notifications.settings.open_command_blocks")
            .into_owned(),
        dispatch_msg(sink, NotificationsMessage::OpenCommandBlocksSettings),
    );

    let mut general_header = SectionHeader::new(
        view.t("notifications.settings.section.general")
            .into_owned(),
        ct,
    )
    .icon(ICON_BELL_ASSET_PATH);
    if state.total_sent > 0 || state.test_sent_feedback {
        let mut header_badges = div().flex().items_center().gap(px(6.0));
        if state.total_sent > 0 {
            let count_s = state.total_sent.to_string();
            header_badges = header_badges.child(
                Badge::new(
                    view.t_args("notifications.settings.sent_count", &[("count", &count_s)]),
                    ct,
                )
                .tone(Tone::Accent)
                .size(ControlSize::Xs),
            );
        }
        if state.test_sent_feedback {
            header_badges = header_badges.child(
                Badge::new(view.t("notifications.settings.test_sent").into_owned(), ct)
                    .tone(Tone::Success)
                    .icon(IconName::Check)
                    .size(ControlSize::Xs),
            );
        }
        general_header = general_header.trailing_element(header_badges);
    }

    // 6. In-app Notification History section
    let mut history_header = SectionHeader::new(
        view.t("notifications.settings.section.history")
            .into_owned(),
        ct,
    )
    .icon(ICON_BELL_ASSET_PATH);
    if !state.history.is_empty() {
        let count_s = state.history.len().to_string();
        history_header = history_header.trailing_element(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    Badge::new(
                        view.t_args(
                            "notifications.settings.history.count",
                            &[("count", &count_s)],
                        ),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                )
                .child(
                    Button::new(
                        "notif-history-clear",
                        view.t("notifications.settings.history.clear").into_owned(),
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
            .padding(6.0)
            .elevation(Elevation::Control)
            .motion(motion)
            .child(
                EmptyState::new(
                    view.t("notifications.settings.history.empty_title")
                        .into_owned(),
                    ct,
                )
                .description(
                    view.t("notifications.settings.history.empty_desc")
                        .into_owned(),
                )
                .icon(ICON_BELL_ASSET_PATH)
                .motion(motion),
            )
    } else {
        let mut list = div().w_full().flex().flex_col().gap(px(2.0));
        for (idx, entry) in state.history.iter().take(12).enumerate() {
            if idx > 0 {
                list = list.child(Divider::horizontal(ct).margin(1.0));
            }
            list = list.child(render_history_row(entry, view, sink));
        }
        Card::new(ct)
            .padding(6.0)
            .elevation(Elevation::Control)
            .motion(motion)
            .child(list)
    };

    let footer_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            Button::new(
                "notif-send-test",
                view.t("notifications.settings.test_button").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(ICON_BELL_ASSET_PATH)
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                NotificationsMessage::SendTestNotification,
            )),
        )
        .child(
            Button::new(
                "notif-reset-defaults",
                view.t("notifications.settings.reset").into_owned(),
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
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(general_header)
        .child(
            ToggleRow::new(
                "notif-enabled",
                view.t("notifications.settings.enabled.title").into_owned(),
                cfg.enabled,
                ct,
            )
            .subtitle(
                view.t("notifications.settings.enabled.subtitle")
                    .into_owned(),
            )
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetEnabled(!cfg.enabled),
            )),
        )
        .child(osc133_banner)
        .child(
            SectionHeader::new(
                view.t("notifications.settings.section.triggers")
                    .into_owned(),
                ct,
            )
            .icon(IconName::Sliders),
        )
        .child(trigger_card)
        .child(
            SectionHeader::new(
                view.t("notifications.settings.section.osc").into_owned(),
                ct,
            )
            .icon(IconName::Zap),
        )
        .child(osc_card)
        .child(
            SectionHeader::new(
                view.t("notifications.settings.section.content")
                    .into_owned(),
                ct,
            )
            .icon(IconName::Terminal),
        )
        .child(
            ToggleRow::new(
                "notif-include-cmd",
                view.t("notifications.settings.include_cmd.title")
                    .into_owned(),
                cfg.include_command_text,
                ct,
            )
            .subtitle(
                view.t("notifications.settings.include_cmd.subtitle")
                    .into_owned(),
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
                view.t("notifications.settings.include_exit.title")
                    .into_owned(),
                cfg.include_exit_code,
                ct,
            )
            .subtitle(
                view.t("notifications.settings.include_exit.subtitle")
                    .into_owned(),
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
                view.t("notifications.settings.bell.title").into_owned(),
                cfg.notify_on_bell,
                ct,
            )
            .subtitle(view.t("notifications.settings.bell.subtitle").into_owned())
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                NotificationsMessage::SetNotifyOnBell(!cfg.notify_on_bell),
            )),
        )
        .child(
            SectionHeader::new(
                view.t("notifications.settings.section.filters")
                    .into_owned(),
                ct,
            )
            .icon(IconName::EyeOff),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div().text_size(px(11.0)).text_color(ct.text_muted).child(
                        view.t("notifications.settings.ignored.subtitle")
                            .into_owned(),
                    ),
                )
                .child(ignored_input),
        )
        .child(Divider::horizontal(ct))
        .child(history_header)
        .child(history_card)
        .child(Divider::horizontal(ct))
        .child(footer_row)
        .into_any_element()
}
