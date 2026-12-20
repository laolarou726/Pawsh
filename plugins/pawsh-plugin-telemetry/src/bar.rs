//! GPUI 0.3 telemetry bar (`TopBar` / `BottomBar`) and compact status-bar segment renderer
//! supporting 4 configurable visual styles (`Compact`, `Bars`, `Detailed`, `Minimal`).

use crate::types::{
    TelemetryConfig, TelemetryPosition, TelemetrySnapshot, TelemetrySource, TelemetryStatus,
    TelemetryStyle, format_mem_pair, format_rate_compact, format_uptime,
};
use crate::{PLUGIN_ID, TAB_TELEMETRY, TelemetryUiMsg};
use gpui::{
    AnyElement, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px, relative,
};
use pawsh_plugin_api::{HostAction, TerminalBarDock};
use pawsh_ui::{
    GlassTokens, HostActionSink, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView,
    render_icon, rgb_to_hsla,
};

const TELEMETRY_BAR_HEIGHT: f32 = 28.0;
const PROGRESS_BAR_WIDTH: f32 = 44.0;
const PROGRESS_BAR_HEIGHT: f32 = 5.0;

/// Color-codes utilization percentages using semantic thresholds (`<65%` green, `65..85%` amber, `>=85%` red).
#[inline]
pub fn usage_threshold_color(pct: f32, theme: &ResolvedTheme) -> Hsla {
    if pct >= 85.0 {
        theme.danger
    } else if pct >= 65.0 {
        theme.warning
    } else {
        theme.success
    }
}

/// Renders the dedicated Top or Bottom telemetry bar (`TerminalBarDock::Top | Bottom`).
pub fn render_telemetry_bar(
    dock: TerminalBarDock,
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let glass = GlassTokens::from_theme(theme);

    let mut left = div()
        .flex_1()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .min_w(px(0.0))
        .overflow_hidden();

    // Source badge (`LOCAL` / `SSH · host`)
    if config.style != TelemetryStyle::Minimal {
        left = left.child(render_source_badge(
            &snapshot.source,
            config.style,
            view,
            theme,
        ));
    }

    match &snapshot.status {
        TelemetryStatus::Ready => match config.style {
            TelemetryStyle::Compact => {
                left = append_compact_metrics(left, config, snapshot, view, theme);
            }
            TelemetryStyle::Bars => {
                left = append_bars_metrics(left, config, snapshot, view, theme, false);
            }
            TelemetryStyle::Detailed => {
                left = append_bars_metrics(left, config, snapshot, view, theme, true);
            }
            TelemetryStyle::Minimal => {
                left = append_minimal_metrics(left, config, snapshot, view, theme);
            }
        },
        TelemetryStatus::Collecting => {
            left = left.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .whitespace_nowrap()
                    .child(view.t("telemetry.status.collecting").into_owned()),
            );
        }
        TelemetryStatus::Unsupported => {
            left = left.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .whitespace_nowrap()
                    .child(view.t("telemetry.status.unsupported").into_owned()),
            );
        }
        TelemetryStatus::Unavailable(_) => {
            left = left.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(theme.warning)
                    .truncate()
                    .whitespace_nowrap()
                    .child(view.t("telemetry.status.unavailable").into_owned()),
            );
        }
    }

    // Right controls: subtle clickable style-cycle pill + settings icon
    let hover_bg = glass.control_hover_bg;
    let style_label = view.t(config.style.i18n_key()).into_owned();
    let cycle_sink = sink.clone();
    let settings_sink = sink.clone();

    let right = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .child(
            div()
                .id("telemetry-cycle-style")
                .h(px(20.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .flex_shrink_0()
                .cursor_pointer()
                .flex()
                .items_center()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    cycle_sink(
                        HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::CycleStyle),
                        window,
                        cx,
                    );
                })
                .child(style_label),
        )
        .child(
            div()
                .id("telemetry-open-settings")
                .w(px(20.0))
                .h(px(20.0))
                .flex_shrink_0()
                .rounded(px(4.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(hover_bg))
                .on_click(move |_, window, cx| {
                    settings_sink(
                        HostAction::OpenSettingsTab(TAB_TELEMETRY.to_string()),
                        window,
                        cx,
                    );
                })
                .child(render_icon(
                    IconName::Sliders,
                    ICON_SM - 2.0,
                    theme.text_muted,
                )),
        );

    let mut bar = div()
        .id(match dock {
            TerminalBarDock::Top => "pawsh-telemetry-top-bar",
            TerminalBarDock::Bottom => "pawsh-telemetry-bottom-bar",
        })
        .h(px(TELEMETRY_BAR_HEIGHT))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .bg(glass.status_bar_bg)
        .border_color(glass.divider)
        .child(left)
        .child(right);

    bar = match dock {
        TerminalBarDock::Top => bar.border_b_1(),
        TerminalBarDock::Bottom => bar.border_t_1(),
    };

    bar.into_any_element()
}

/// Renders compact telemetry segments embedded inside `pawsh.status_bar` (`TelemetryPosition::StatusBar`).
pub fn render_status_bar_segments(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !config.enabled || config.position != TelemetryPosition::StatusBar {
        return Vec::new();
    }
    let theme = view.theme.as_ref();
    let hover_bg = theme.control_hover_bg;
    let click_sink = sink.clone();

    let mut cluster = div()
        .id("telemetry-status-segment")
        .h(px(20.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .flex_shrink_0()
        .whitespace_nowrap()
        .cursor_pointer()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            click_sink(
                HostAction::OpenSettingsTab(TAB_TELEMETRY.to_string()),
                window,
                cx,
            );
        });

    match &snapshot.status {
        TelemetryStatus::Ready => {
            if config.show_cpu {
                let cpu_color = usage_threshold_color(snapshot.cpu_usage_pct, theme);
                let cpu_label = view.t("telemetry.metric.cpu").into_owned();
                if config.style == TelemetryStyle::Bars {
                    cluster = cluster.child(render_mini_bar_metric(
                        cpu_label,
                        snapshot.cpu_usage_pct,
                        format!("{:.0}%", snapshot.cpu_usage_pct),
                        cpu_color,
                        theme,
                    ));
                } else {
                    cluster = cluster.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cpu_color)
                            .child(format!("{cpu_label} {:.0}%", snapshot.cpu_usage_pct)),
                    );
                }
            }
            if config.show_mem && snapshot.mem_total_bytes > 0 {
                let mem_pct = snapshot.mem_usage_pct();
                let mem_color = usage_threshold_color(mem_pct, theme);
                let mem_label = view.t("telemetry.metric.mem").into_owned();
                let pair = format_mem_pair(snapshot.mem_used_bytes, snapshot.mem_total_bytes);
                if config.style == TelemetryStyle::Bars {
                    cluster = cluster.child(render_mini_bar_metric(
                        mem_label, mem_pct, pair, mem_color, theme,
                    ));
                } else {
                    cluster = cluster.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(format!("· {mem_label} {pair}")),
                    );
                }
            }
            if config.show_net {
                cluster = cluster.child(render_net_compact(
                    snapshot.net_rx_bytes_per_sec,
                    snapshot.net_tx_bytes_per_sec,
                    theme,
                ));
            }
        }
        TelemetryStatus::Collecting => {
            cluster = cluster.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(theme.text_muted)
                    .child(view.t("telemetry.status.collecting").into_owned()),
            );
        }
        TelemetryStatus::Unsupported => {
            cluster = cluster.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(theme.text_muted)
                    .child("—"),
            );
        }
        TelemetryStatus::Unavailable(_) => {
            cluster = cluster.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(theme.warning)
                    .child(view.t("telemetry.status.unavailable").into_owned()),
            );
        }
    }

    vec![cluster.into_any_element()]
}

fn render_source_badge(
    source: &TelemetrySource,
    style: TelemetryStyle,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> AnyElement {
    let (icon, text, fg, bg) = match source {
        TelemetrySource::Local => (
            IconName::Terminal,
            view.t("telemetry.badge.local").into_owned(),
            theme.text_muted,
            theme.pill_bg,
        ),
        TelemetrySource::Remote { host } => {
            let ssh_tag = view.t("telemetry.badge.ssh");
            let label = if style == TelemetryStyle::Detailed && !host.is_empty() {
                format!("{ssh_tag} · {host}")
            } else {
                ssh_tag.into_owned()
            };
            (
                IconName::Server,
                label,
                theme.accent,
                theme.accent_subtle_bg,
            )
        }
    };

    div()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(bg)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .child(render_icon(icon, 11.0, fg).flex_shrink_0())
        .child(
            div()
                .max_w(px(160.0))
                .text_size(px(10.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(fg)
                .whitespace_nowrap()
                .truncate()
                .child(text),
        )
        .into_any_element()
}

fn append_compact_metrics(
    mut row: gpui::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> gpui::Div {
    if config.show_cpu {
        let color = usage_threshold_color(snap.cpu_usage_pct, theme);
        let label = view.t("telemetry.metric.cpu");
        row = row.child(metric_pill(
            format!("{label} {:.0}%", snap.cpu_usage_pct),
            color,
            theme,
        ));
    }

    if config.show_mem && snap.mem_total_bytes > 0 {
        let color = usage_threshold_color(snap.mem_usage_pct(), theme);
        let label = view.t("telemetry.metric.mem");
        let pair = format_mem_pair(snap.mem_used_bytes, snap.mem_total_bytes);
        row = row.child(metric_pill(format!("{label} {pair}"), color, theme));
    }

    if config.show_net {
        row = row.child(
            div()
                .h(px(18.0))
                .px(px(6.0))
                .rounded(px(4.0))
                .bg(theme.pill_bg)
                .flex_shrink_0()
                .whitespace_nowrap()
                .flex()
                .items_center()
                .child(render_net_compact(
                    snap.net_rx_bytes_per_sec,
                    snap.net_tx_bytes_per_sec,
                    theme,
                )),
        );
    }

    if config.show_cpu_model {
        let model = snap.short_cpu_model();
        if !model.is_empty() {
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(model),
            );
        }
    }

    if config.show_load_uptime {
        row = append_load_uptime(row, snap, view, theme);
    }

    row
}

fn append_bars_metrics(
    mut row: gpui::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    detailed: bool,
) -> gpui::Div {
    if config.show_cpu {
        let color = usage_threshold_color(snap.cpu_usage_pct, theme);
        let label = view.t("telemetry.metric.cpu").into_owned();
        row = row.child(render_mini_bar_metric(
            label,
            snap.cpu_usage_pct,
            format!("{:.0}%", snap.cpu_usage_pct),
            color,
            theme,
        ));
    }

    if config.show_mem && snap.mem_total_bytes > 0 {
        let pct = snap.mem_usage_pct();
        let color = usage_threshold_color(pct, theme);
        let label = view.t("telemetry.metric.mem").into_owned();
        let val = format_mem_pair(snap.mem_used_bytes, snap.mem_total_bytes);
        row = row.child(render_mini_bar_metric(label, pct, val, color, theme));
    }

    if config.show_net {
        row = row.child(render_net_compact(
            snap.net_rx_bytes_per_sec,
            snap.net_tx_bytes_per_sec,
            theme,
        ));
    }

    if config.show_cpu_model {
        let model = snap.short_cpu_model();
        if !model.is_empty() {
            let label = if detailed && snap.cpu_cores > 0 {
                let cores_s = snap.cpu_cores.to_string();
                let cores_tag = view.t_args("telemetry.metric.cores", &[("count", &cores_s)]);
                format!("·  {model} ({cores_tag})")
            } else {
                format!("·  {model}")
            };
            row = row.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(label),
            );
        } else if detailed && snap.cpu_cores > 0 {
            let cores_s = snap.cpu_cores.to_string();
            let cores_tag = view.t_args("telemetry.metric.cores", &[("count", &cores_s)]);
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .child(format!("·  {cores_tag}")),
            );
        }
    }

    if config.show_load_uptime {
        row = append_load_uptime(row, snap, view, theme);
    }

    row
}

fn append_minimal_metrics(
    mut row: gpui::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> gpui::Div {
    let mut parts: Vec<String> = Vec::with_capacity(5);
    if let TelemetrySource::Remote { host } = &snap.source
        && !host.is_empty()
    {
        parts.push(host.clone());
    }
    if config.show_cpu {
        parts.push(format!("{:.0}%", snap.cpu_usage_pct));
    }
    if config.show_mem && snap.mem_total_bytes > 0 {
        parts.push(format_mem_pair(snap.mem_used_bytes, snap.mem_total_bytes));
    }
    if config.show_net {
        parts.push(format!(
            "↓{} ↑{}",
            format_rate_compact(snap.net_rx_bytes_per_sec),
            format_rate_compact(snap.net_tx_bytes_per_sec)
        ));
    }
    if config.show_load_uptime {
        if let Some((l1, l5, l15)) = snap.load_avg {
            parts.push(format!("{l1:.2} {l5:.2} {l15:.2}"));
        }
        if let Some(up) = snap.uptime_secs {
            parts.push(format!(
                "{} {}",
                view.t("telemetry.metric.up"),
                format_uptime(up)
            ));
        }
    }

    row = row.child(
        div()
            .flex_1()
            .min_w(px(0.0))
            .text_size(px(11.0))
            .text_color(theme.text_muted)
            .truncate()
            .child(parts.join("  ·  ")),
    );
    row
}

fn append_load_uptime(
    mut row: gpui::Div,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> gpui::Div {
    let mut parts: Vec<String> = Vec::with_capacity(2);
    if let Some((l1, l5, l15)) = snap.load_avg {
        let load_lbl = view.t("telemetry.metric.load");
        parts.push(format!("{load_lbl} {l1:.2} {l5:.2} {l15:.2}"));
    }
    if let Some(up) = snap.uptime_secs {
        let up_lbl = view.t("telemetry.metric.up");
        parts.push(format!("{up_lbl} {}", format_uptime(up)));
    }
    if !parts.is_empty() {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .text_color(theme.text_muted)
                .child(parts.join("  ·  ")),
        );
    }
    row
}

fn metric_pill(text: String, accent_fg: Hsla, theme: &ResolvedTheme) -> AnyElement {
    div()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(px(4.0))
        .bg(theme.pill_bg)
        .flex()
        .items_center()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(accent_fg)
        .child(text)
        .into_any_element()
}

fn render_mini_bar_metric(
    label: String,
    pct: f32,
    value_text: String,
    bar_color: Hsla,
    theme: &ResolvedTheme,
) -> AnyElement {
    let frac = (pct / 100.0).clamp(0.0, 1.0);
    let track_bg = theme.control_active_bg;

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(5.0))
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(
            div()
                .w(px(PROGRESS_BAR_WIDTH))
                .h(px(PROGRESS_BAR_HEIGHT))
                .flex_shrink_0()
                .rounded_full()
                .overflow_hidden()
                .bg(track_bg)
                .child(
                    div()
                        .h_full()
                        .w(relative(frac))
                        .rounded_full()
                        .bg(bar_color),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(value_text),
        )
        .into_any_element()
}

fn render_net_compact(rx_bps: u64, tx_bps: u64, theme: &ResolvedTheme) -> AnyElement {
    let rx_color = if rx_bps > 0 {
        theme.success
    } else {
        theme.text_muted
    };
    let tx_color = if tx_bps > 0 {
        theme.accent
    } else {
        rgb_to_hsla(theme.palette.colors.text_muted, 0.85)
    };

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rx_color)
                .child(format!("↓{}", format_rate_compact(rx_bps))),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tx_color)
                .child(format!("↑{}", format_rate_compact(tx_bps))),
        )
        .into_any_element()
}
