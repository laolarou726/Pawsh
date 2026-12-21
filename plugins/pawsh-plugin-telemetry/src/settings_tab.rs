//! Preferences slide-over drawer settings tab for `pawsh.telemetry`.

use crate::bar::{effective_motion, usage_threshold_tone};
use crate::types::{
    TelemetryConfig, TelemetryPosition, TelemetrySnapshot, TelemetrySource, TelemetryStatus,
    TelemetryStyle, format_mem_pair, format_rate, format_uptime,
};
use crate::{PLUGIN_ID, TelemetryUiMsg};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Card, ControlSize, Divider, Icon, ProgressBar, SectionHeader, SegmentedControl,
    SegmentedItem, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::{HostActionSink, ICON_SECTION, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the `Telemetry` settings tab inside Core's Preferences drawer.
pub fn render_settings_tab(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = effective_motion(view);

    // Header
    let header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .pb(px(4.0))
        .child(
            div()
                .w(px(30.0))
                .h(px(30.0))
                .flex_shrink_0()
                .rounded(px(ct.radius_md))
                .bg(ct.accent_subtle)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Zap, ICON_SECTION, ct.accent)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ct.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.t("telemetry.header.title").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(ct.text_muted)
                        .child(view.t("telemetry.header.subtitle").into_owned()),
                ),
        );

    // Master enable toggle
    let enabled_sink = Rc::clone(sink);
    let enabled_next = !config.enabled;
    let enabled_toggle = ToggleRow::new(
        "telemetry-set-enabled",
        view.t("telemetry.toggle.enabled.title").into_owned(),
        config.enabled,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.enabled.desc").into_owned())
    .motion(motion)
    .on_toggle(move |window, cx| {
        enabled_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetEnabled(enabled_next)),
            window,
            cx,
        );
    });

    let child_disabled = !config.enabled;

    // Position 3-way SegmentedControl (gliding active pill)
    let pos_idx = TelemetryPosition::ALL
        .iter()
        .position(|&p| p == config.position)
        .unwrap_or(0);
    let pos_items: Vec<SegmentedItem> = TelemetryPosition::ALL
        .iter()
        .map(|pos| SegmentedItem::new(view.t(pos.i18n_key()).into_owned()))
        .collect();
    let pos_sink = Rc::clone(sink);
    let pos_row = SegmentedControl::new("telemetry-pos-seg", pos_items, pos_idx, ct)
        .size(ControlSize::Sm)
        .disabled(child_disabled)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&pos) = TelemetryPosition::ALL.get(idx) {
                pos_sink(
                    HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetPosition(pos)),
                    window,
                    cx,
                );
            }
        });

    // Visual Style 4-way SegmentedControl (gliding active pill)
    let style_idx = TelemetryStyle::ALL
        .iter()
        .position(|&s| s == config.style)
        .unwrap_or(0);
    let style_items: Vec<SegmentedItem> = TelemetryStyle::ALL
        .iter()
        .map(|style| SegmentedItem::new(view.t(style.i18n_key()).into_owned()))
        .collect();
    let style_sink = Rc::clone(sink);
    let style_row = SegmentedControl::new("telemetry-style-seg", style_items, style_idx, ct)
        .size(ControlSize::Sm)
        .disabled(child_disabled)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            if let Some(&style) = TelemetryStyle::ALL.get(idx) {
                style_sink(
                    HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetStyle(style)),
                    window,
                    cx,
                );
            }
        });

    // Refresh interval 3-way SegmentedControl (1s / 2s / 5s)
    let interval_idx = TelemetryConfig::REFRESH_PRESETS
        .iter()
        .position(|&s| s == config.refresh_interval_secs)
        .unwrap_or(1);
    let interval_items: Vec<SegmentedItem> = TelemetryConfig::REFRESH_PRESETS
        .iter()
        .map(|secs| SegmentedItem::new(format!("{secs}s")))
        .collect();
    let interval_sink = Rc::clone(sink);
    let interval_row =
        SegmentedControl::new("telemetry-interval-seg", interval_items, interval_idx, ct)
            .size(ControlSize::Sm)
            .disabled(child_disabled)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&secs) = TelemetryConfig::REFRESH_PRESETS.get(idx) {
                    interval_sink(
                        HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetRefreshSecs(secs)),
                        window,
                        cx,
                    );
                }
            });

    // Per-metric toggles
    let cpu_sink = Rc::clone(sink);
    let cpu_next = !config.show_cpu;
    let cpu_toggle = ToggleRow::new(
        "telemetry-toggle-cpu",
        view.t("telemetry.toggle.cpu.title").into_owned(),
        config.show_cpu,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.cpu.desc").into_owned())
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        cpu_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowCpu(cpu_next)),
            window,
            cx,
        );
    });

    let mem_sink = Rc::clone(sink);
    let mem_next = !config.show_mem;
    let mem_toggle = ToggleRow::new(
        "telemetry-toggle-mem",
        view.t("telemetry.toggle.mem.title").into_owned(),
        config.show_mem,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.mem.desc").into_owned())
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        mem_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowMem(mem_next)),
            window,
            cx,
        );
    });

    let net_sink = Rc::clone(sink);
    let net_next = !config.show_net;
    let net_toggle = ToggleRow::new(
        "telemetry-toggle-net",
        view.t("telemetry.toggle.net.title").into_owned(),
        config.show_net,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.net.desc").into_owned())
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        net_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowNet(net_next)),
            window,
            cx,
        );
    });

    let model_sink = Rc::clone(sink);
    let model_next = !config.show_cpu_model;
    let model_toggle = ToggleRow::new(
        "telemetry-toggle-cpu-model",
        view.t("telemetry.toggle.cpu_model.title").into_owned(),
        config.show_cpu_model,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.cpu_model.desc").into_owned())
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        model_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowCpuModel(model_next)),
            window,
            cx,
        );
    });

    let load_sink = Rc::clone(sink);
    let load_next = !config.show_load_uptime;
    let load_toggle = ToggleRow::new(
        "telemetry-toggle-load-uptime",
        view.t("telemetry.toggle.load_uptime.title").into_owned(),
        config.show_load_uptime,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.load_uptime.desc").into_owned())
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        load_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowLoadUptime(load_next)),
            window,
            cx,
        );
    });

    let remote_sink = Rc::clone(sink);
    let remote_next = !config.remote_enabled;
    let remote_toggle = ToggleRow::new(
        "telemetry-toggle-remote",
        view.t("telemetry.toggle.remote.title").into_owned(),
        config.remote_enabled,
        ct,
    )
    .subtitle(view.t("telemetry.toggle.remote.desc").into_owned())
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        remote_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetRemoteEnabled(remote_next)),
            window,
            cx,
        );
    });

    // Live Snapshot Summary Card / Status Banner
    let (source_label, source_tone, source_icon) = match &snapshot.source {
        TelemetrySource::Local => (
            view.t("telemetry.badge.local").into_owned(),
            Tone::Neutral,
            IconName::Terminal,
        ),
        TelemetrySource::Remote { host } => (
            format!("{} · {host}", view.t("telemetry.badge.ssh")),
            Tone::Accent,
            IconName::Server,
        ),
    };

    let live_section: AnyElement = match &snapshot.status {
        TelemetryStatus::Ready => {
            let cpu_pct = snapshot.cpu_usage_pct;
            let mem_pct = snapshot.mem_usage_pct();
            let cpu_label = view.t("telemetry.metric.cpu").into_owned();
            let mem_label = view.t("telemetry.metric.mem").into_owned();
            let mem_pair = format_mem_pair(snapshot.mem_used_bytes, snapshot.mem_total_bytes);

            let mut detail_parts = vec![format!(
                "↓{}  ↑{}",
                format_rate(snapshot.net_rx_bytes_per_sec),
                format_rate(snapshot.net_tx_bytes_per_sec),
            )];
            let model = snapshot.short_cpu_model();
            if !model.is_empty() {
                let cores_s = snapshot.cpu_cores.to_string();
                let cores_tag = view.t_args("telemetry.metric.cores", &[("count", &cores_s)]);
                detail_parts.push(format!("{model} ({cores_tag})"));
            }
            if let Some(up) = snapshot.uptime_secs {
                detail_parts.push(format!(
                    "{} {}",
                    view.t("telemetry.metric.up"),
                    format_uptime(up)
                ));
            }

            let mut body = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            Badge::new(source_label, ct)
                                .tone(source_tone)
                                .size(ControlSize::Sm)
                                .max_width(220.0)
                                .icon(source_icon),
                        )
                        .child(StatusDot::from_tone(Tone::Success, ct).size(7.0)),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(ct.text_muted)
                                        .child(cpu_label),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ct.text)
                                        .child(format!("{cpu_pct:.0}%")),
                                ),
                        )
                        .child(
                            ProgressBar::new(
                                "telemetry-settings-cpu-bar",
                                (cpu_pct / 100.0).clamp(0.0, 1.0),
                                ct,
                            )
                            .height(5.0)
                            .tone(usage_threshold_tone(cpu_pct))
                            .motion(motion),
                        ),
                );

            if snapshot.mem_total_bytes > 0 {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(px(11.0))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(ct.text_muted)
                                        .child(mem_label),
                                )
                                .child(
                                    div()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ct.text)
                                        .child(mem_pair),
                                ),
                        )
                        .child(
                            ProgressBar::new(
                                "telemetry-settings-mem-bar",
                                (mem_pct / 100.0).clamp(0.0, 1.0),
                                ct,
                            )
                            .height(5.0)
                            .tone(usage_threshold_tone(mem_pct))
                            .motion(motion),
                        ),
                );
            }

            let mut details_col = div().w_full().min_w(px(0.0)).flex().flex_col().gap(px(2.0));
            for part in detail_parts {
                details_col = details_col.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(part),
                );
            }
            body = body.child(details_col);

            Card::new(ct)
                .padding(11.0)
                .motion(motion)
                .child(body)
                .into_any_element()
        }
        TelemetryStatus::Collecting => Card::new(ct)
            .padding(11.0)
            .motion(motion)
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                StatusDot::from_tone(Tone::Accent, ct)
                                    .size(7.0)
                                    .pulsing("telemetry-settings-collecting-dot", true)
                                    .motion(motion),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(11.5))
                                    .text_color(ct.text_muted)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(view.t("telemetry.status.collecting").into_owned()),
                            ),
                    )
                    .child(
                        Badge::new(source_label, ct)
                            .tone(source_tone)
                            .size(ControlSize::Xs)
                            .max_width(180.0)
                            .icon(source_icon),
                    ),
            )
            .into_any_element(),
        TelemetryStatus::Unsupported => Banner::new(
            "telemetry-settings-unsupported",
            view.t("telemetry.status.unsupported").into_owned(),
            ct,
        )
        .title(source_label)
        .tone(Tone::Neutral)
        .icon(IconName::ShieldAlert)
        .motion(motion)
        .into_any_element(),
        TelemetryStatus::Unavailable(reason) => Banner::new(
            "telemetry-settings-unavailable",
            format!("{} ({reason})", view.t("telemetry.status.unavailable")),
            ct,
        )
        .title(source_label)
        .tone(Tone::Warning)
        .icon(IconName::ShieldAlert)
        .motion(motion)
        .into_any_element(),
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(header)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("telemetry.section.display").into_owned(),
            ct,
        ))
        .child(enabled_toggle)
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text_muted)
                        .child(view.t("telemetry.field.position").into_owned()),
                )
                .child(pos_row),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(ct.text_muted)
                        .child(view.t("telemetry.field.style").into_owned()),
                )
                .child(style_row),
        )
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("telemetry.section.metrics").into_owned(),
            ct,
        ))
        .child(cpu_toggle)
        .child(mem_toggle)
        .child(net_toggle)
        .child(model_toggle)
        .child(load_toggle)
        .child(Divider::horizontal(ct))
        .child(
            SectionHeader::new(view.t("telemetry.section.sampling").into_owned(), ct)
                .trailing(format!("{}s", config.refresh_interval_secs)),
        )
        .child(interval_row)
        .child(remote_toggle)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(
            view.t("telemetry.section.live").into_owned(),
            ct,
        ))
        .child(live_section)
        .into_any_element()
}
