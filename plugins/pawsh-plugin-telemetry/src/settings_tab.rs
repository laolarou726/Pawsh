//! Preferences slide-over drawer settings tab for `pawsh.telemetry`.

use crate::types::{
    TelemetryConfig, TelemetryPosition, TelemetrySnapshot, TelemetrySource, TelemetryStatus,
    TelemetryStyle, format_mem_pair, format_rate, format_uptime,
};
use crate::{PLUGIN_ID, TelemetryUiMsg};
use gpui::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_SECTION, IconName, WorkspaceRenderView, render_icon, section_divider,
    section_header, segmented_option, toggle_row,
};

/// Renders the `Telemetry` settings tab inside Core's Preferences drawer.
pub fn render_settings_tab(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();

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
                .rounded(px(8.0))
                .bg(theme.accent_subtle_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(render_icon(IconName::Zap, ICON_SECTION, theme.accent)),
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
                        .text_color(theme.text)
                        .truncate()
                        .child(view.t("telemetry.header.title").into_owned()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(view.t("telemetry.header.subtitle").into_owned()),
                ),
        );

    // Master enable toggle
    let enabled_sink = sink.clone();
    let enabled_next = !config.enabled;
    let enabled_toggle = toggle_row(
        "telemetry-set-enabled",
        view.t("telemetry.toggle.enabled.title").into_owned(),
        view.t("telemetry.toggle.enabled.desc").into_owned(),
        config.enabled,
        theme,
        move |window, cx| {
            enabled_sink(
                HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetEnabled(enabled_next)),
                window,
                cx,
            );
        },
    );

    // Position 3-way segmented control
    let mut pos_row = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .overflow_hidden()
        .flex()
        .flex_row()
        .gap(px(3.0));
    for pos in TelemetryPosition::ALL {
        let s = sink.clone();
        let active = config.position == pos;
        let id = format!("telemetry-pos-{pos:?}");
        pos_row = pos_row.child(segmented_option(
            id,
            view.t(pos.i18n_key()).into_owned(),
            None,
            active,
            theme,
            move |window, cx| {
                s(
                    HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetPosition(pos)),
                    window,
                    cx,
                );
            },
        ));
    }

    // Visual Style 4-way segmented control
    let mut style_row = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .overflow_hidden()
        .flex()
        .flex_row()
        .gap(px(3.0));
    for style in TelemetryStyle::ALL {
        let s = sink.clone();
        let active = config.style == style;
        let id = format!("telemetry-style-{style:?}");
        style_row = style_row.child(segmented_option(
            id,
            view.t(style.i18n_key()).into_owned(),
            None,
            active,
            theme,
            move |window, cx| {
                s(
                    HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetStyle(style)),
                    window,
                    cx,
                );
            },
        ));
    }

    // Refresh interval 3-way segmented control (1s / 2s / 5s)
    let mut interval_row = div()
        .w_full()
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .overflow_hidden()
        .flex()
        .flex_row()
        .gap(px(3.0));
    for secs in TelemetryConfig::REFRESH_PRESETS {
        let s = sink.clone();
        let active = config.refresh_interval_secs == secs;
        interval_row = interval_row.child(segmented_option(
            format!("telemetry-interval-{secs}s"),
            format!("{secs}s"),
            None,
            active,
            theme,
            move |window, cx| {
                s(
                    HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetRefreshSecs(secs)),
                    window,
                    cx,
                );
            },
        ));
    }

    // Per-metric toggles
    let cpu_sink = sink.clone();
    let cpu_next = !config.show_cpu;
    let cpu_toggle = toggle_row(
        "telemetry-toggle-cpu",
        view.t("telemetry.toggle.cpu.title").into_owned(),
        view.t("telemetry.toggle.cpu.desc").into_owned(),
        config.show_cpu,
        theme,
        move |window, cx| {
            cpu_sink(
                HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowCpu(cpu_next)),
                window,
                cx,
            );
        },
    );

    let mem_sink = sink.clone();
    let mem_next = !config.show_mem;
    let mem_toggle = toggle_row(
        "telemetry-toggle-mem",
        view.t("telemetry.toggle.mem.title").into_owned(),
        view.t("telemetry.toggle.mem.desc").into_owned(),
        config.show_mem,
        theme,
        move |window, cx| {
            mem_sink(
                HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowMem(mem_next)),
                window,
                cx,
            );
        },
    );

    let net_sink = sink.clone();
    let net_next = !config.show_net;
    let net_toggle = toggle_row(
        "telemetry-toggle-net",
        view.t("telemetry.toggle.net.title").into_owned(),
        view.t("telemetry.toggle.net.desc").into_owned(),
        config.show_net,
        theme,
        move |window, cx| {
            net_sink(
                HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowNet(net_next)),
                window,
                cx,
            );
        },
    );

    let model_sink = sink.clone();
    let model_next = !config.show_cpu_model;
    let model_toggle = toggle_row(
        "telemetry-toggle-cpu-model",
        view.t("telemetry.toggle.cpu_model.title").into_owned(),
        view.t("telemetry.toggle.cpu_model.desc").into_owned(),
        config.show_cpu_model,
        theme,
        move |window, cx| {
            model_sink(
                HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetShowCpuModel(model_next)),
                window,
                cx,
            );
        },
    );

    let load_sink = sink.clone();
    let load_next = !config.show_load_uptime;
    let load_toggle = toggle_row(
        "telemetry-toggle-load-uptime",
        view.t("telemetry.toggle.load_uptime.title").into_owned(),
        view.t("telemetry.toggle.load_uptime.desc").into_owned(),
        config.show_load_uptime,
        theme,
        move |window, cx| {
            load_sink(
                HostAction::plugin_message(
                    PLUGIN_ID,
                    TelemetryUiMsg::SetShowLoadUptime(load_next),
                ),
                window,
                cx,
            );
        },
    );

    let remote_sink = sink.clone();
    let remote_next = !config.remote_enabled;
    let remote_toggle = toggle_row(
        "telemetry-toggle-remote",
        view.t("telemetry.toggle.remote.title").into_owned(),
        view.t("telemetry.toggle.remote.desc").into_owned(),
        config.remote_enabled,
        theme,
        move |window, cx| {
            remote_sink(
                HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetRemoteEnabled(remote_next)),
                window,
                cx,
            );
        },
    );

    // Live Snapshot Summary Card
    let source_label = match &snapshot.source {
        TelemetrySource::Local => view.t("telemetry.badge.local").into_owned(),
        TelemetrySource::Remote { host } => format!("{} · {host}", view.t("telemetry.badge.ssh")),
    };
    let summary_text = match &snapshot.status {
        TelemetryStatus::Ready => {
            let mut lines = vec![format!(
                "{} {:.0}%  ·  {} {}  ·  ↓{}  ↑{}",
                view.t("telemetry.metric.cpu"),
                snapshot.cpu_usage_pct,
                view.t("telemetry.metric.mem"),
                format_mem_pair(snapshot.mem_used_bytes, snapshot.mem_total_bytes),
                format_rate(snapshot.net_rx_bytes_per_sec),
                format_rate(snapshot.net_tx_bytes_per_sec),
            )];
            let model = snapshot.short_cpu_model();
            if !model.is_empty() {
                let cores_s = snapshot.cpu_cores.to_string();
                let cores_tag = view.t_args("telemetry.metric.cores", &[("count", &cores_s)]);
                lines.push(format!("{model} ({cores_tag})"));
            }
            if let Some(up) = snapshot.uptime_secs {
                lines.push(format!(
                    "{} {}",
                    view.t("telemetry.metric.up"),
                    format_uptime(up)
                ));
            }
            lines.join("\n")
        }
        TelemetryStatus::Collecting => view.t("telemetry.status.collecting").into_owned(),
        TelemetryStatus::Unsupported => view.t("telemetry.status.unsupported").into_owned(),
        TelemetryStatus::Unavailable(reason) => {
            format!("{} ({reason})", view.t("telemetry.status.unavailable"))
        }
    };

    let live_card = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.accent)
                .truncate()
                .child(source_label),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_size(px(11.5))
                .text_color(theme.text)
                .child(summary_text),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(header)
        .child(section_divider(theme))
        .child(section_header(
            view.t("telemetry.section.display").into_owned(),
            None,
            theme,
        ))
        .child(enabled_toggle)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(view.t("telemetry.field.position").into_owned()),
                )
                .child(pos_row),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .child(view.t("telemetry.field.style").into_owned()),
                )
                .child(style_row),
        )
        .child(section_divider(theme))
        .child(section_header(
            view.t("telemetry.section.metrics").into_owned(),
            None,
            theme,
        ))
        .child(cpu_toggle)
        .child(mem_toggle)
        .child(net_toggle)
        .child(model_toggle)
        .child(load_toggle)
        .child(section_divider(theme))
        .child(section_header(
            view.t("telemetry.section.sampling").into_owned(),
            Some(format!("{}s", config.refresh_interval_secs).into()),
            theme,
        ))
        .child(interval_row)
        .child(remote_toggle)
        .child(section_divider(theme))
        .child(section_header(
            view.t("telemetry.section.live").into_owned(),
            None,
            theme,
        ))
        .child(live_card)
        .into_any_element()
}
