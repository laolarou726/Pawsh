//! Preferences slide-over drawer settings tab for `pawsh.telemetry`.

use crate::bar::{TelemetryLeafCtx, TelemetryRenderEnv, effective_motion, usage_threshold_tone};
use crate::collector::TelemetrySharedState;
use crate::i18n::TelemetryKey;
use crate::types::{
    TelemetryConfig, TelemetryPosition, TelemetrySnapshot, TelemetrySource, TelemetryStatus,
    TelemetryStyle, format_mem_pair, format_rate, format_uptime,
};
use crate::{PLUGIN_ID, TelemetryUiMsg};
use gpui_kit::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled,
    Window, div,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Banner, Card, ControlSize, Icon, ProgressBar, SectionHeader, SegmentedControl, SegmentedItem,
    SettingRow, SettingsGroup, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Isolated GPUI leaf view for the live telemetry snapshot card inside Settings -> Telemetry.
pub struct TelemetrySettingsLiveLeafView {
    shared: Arc<TelemetrySharedState>,
    ctx: Rc<RefCell<Option<TelemetryLeafCtx>>>,
}

impl TelemetrySettingsLiveLeafView {
    pub(crate) fn new(
        shared: Arc<TelemetrySharedState>,
        ctx: Rc<RefCell<Option<TelemetryLeafCtx>>>,
    ) -> Self {
        Self { shared, ctx }
    }
}

impl Render for TelemetrySettingsLiveLeafView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ctx) = self.ctx.borrow().clone() else {
            return div().into_any_element();
        };
        let snap = self.shared.current_snapshot();
        render_live_snapshot_section(&snap, &ctx.as_env())
    }
}

/// Renders the `Telemetry` settings tab inside Core's Preferences drawer.
pub fn render_settings_tab(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_settings_tab_with_live_slot(config, snapshot, view, sink, None)
}

pub(crate) fn render_settings_tab_with_live_slot(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
    live_slot: Option<AnyElement>,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = effective_motion(view);

    // Master enable toggle
    let enabled_sink = Rc::clone(sink);
    let enabled_next = !config.enabled;
    let enabled_toggle = ToggleRow::new(
        "telemetry-set-enabled",
        view.msg(TelemetryKey::ToggleEnabledTitle),
        config.enabled,
        ct,
    )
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
        .map(|pos| SegmentedItem::new(view.msg(pos.message_key())))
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
        .map(|style| SegmentedItem::new(view.msg(style.message_key())))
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
        view.msg(TelemetryKey::ToggleCpuTitle),
        config.show_cpu,
        ct,
    )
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
        view.msg(TelemetryKey::ToggleMemTitle),
        config.show_mem,
        ct,
    )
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
        view.msg(TelemetryKey::ToggleNetTitle),
        config.show_net,
        ct,
    )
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
        view.msg(TelemetryKey::ToggleCpuModelTitle),
        config.show_cpu_model,
        ct,
    )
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
        view.msg(TelemetryKey::ToggleLoadUptimeTitle),
        config.show_load_uptime,
        ct,
    )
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
        view.msg(TelemetryKey::ToggleRemoteTitle),
        config.remote_enabled,
        ct,
    )
    .disabled(child_disabled)
    .motion(motion)
    .on_toggle(move |window, cx| {
        remote_sink(
            HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::SetRemoteEnabled(remote_next)),
            window,
            cx,
        );
    });

    let live_section = live_slot.unwrap_or_else(|| {
        render_live_snapshot_section(snapshot, &TelemetryRenderEnv::from_view(view))
    });

    let display_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(enabled_toggle)
        .child(
            SettingRow::new(
                "telemetry-pos-row",
                view.msg(TelemetryKey::FieldPosition),
                ct,
            )
            .indent(true)
            .stacked(true)
            .disabled(child_disabled)
            .control(pos_row)
            .motion(motion),
        )
        .child(
            SettingRow::new(
                "telemetry-style-row",
                view.msg(TelemetryKey::FieldStyle),
                ct,
            )
            .indent(true)
            .stacked(true)
            .disabled(child_disabled)
            .control(style_row)
            .motion(motion),
        );

    let metrics_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(cpu_toggle)
        .child(mem_toggle)
        .child(net_toggle)
        .child(model_toggle)
        .child(load_toggle);

    let sampling_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(
            SettingRow::new(
                "telemetry-interval-row",
                view.msg(TelemetryKey::FieldInterval),
                ct,
            )
            .disabled(child_disabled)
            .control(interval_row.compact())
            .motion(motion),
        )
        .child(remote_toggle);

    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(header)
            .child(body)
    };

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(section(
            SectionHeader::new(view.msg(TelemetryKey::SectionDisplay), ct),
            display_group.into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(TelemetryKey::SectionMetrics), ct),
            metrics_group.into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(TelemetryKey::SectionSampling), ct)
                .trailing(format!("{}s", config.refresh_interval_secs)),
            sampling_group.into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(TelemetryKey::SectionLive), ct),
            live_section,
        ))
        .into_any_element()
}

fn render_live_snapshot_section(
    snapshot: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
) -> AnyElement {
    let ct = &env.theme.components;
    let motion = env.motion;

    let (source_label, source_tone, source_icon): (SharedString, Tone, IconName) =
        match &snapshot.source {
            TelemetrySource::Local => (
                env.msg(TelemetryKey::BadgeLocal),
                Tone::Neutral,
                IconName::Cpu,
            ),
            TelemetrySource::Remote { host } => (
                SharedString::from(format!("{} · {host}", env.msg(TelemetryKey::BadgeSsh))),
                Tone::Accent,
                IconName::Server,
            ),
        };

    match &snapshot.status {
        TelemetryStatus::Ready => {
            let cpu_pct = snapshot.cpu_usage_pct;
            let mem_pct = snapshot.mem_usage_pct();
            let cpu_label = env.msg(TelemetryKey::MetricCpu);
            let mem_label = env.msg(TelemetryKey::MetricMem);
            let mem_pair = format_mem_pair(snapshot.mem_used_bytes, snapshot.mem_total_bytes);

            let mut detail_parts = vec![format!(
                "↓{}  ↑{}",
                format_rate(snapshot.net_rx_bytes_per_sec),
                format_rate(snapshot.net_tx_bytes_per_sec),
            )];
            let model = snapshot.short_cpu_model();
            if !model.is_empty() {
                let cores_tag = env.fmt(TelemetryKey::metric_cores(snapshot.cpu_cores));
                detail_parts.push(format!("{model} ({cores_tag})"));
            }
            if let Some(up) = snapshot.uptime_secs {
                detail_parts.push(format!(
                    "{} {}",
                    env.msg(TelemetryKey::MetricUp),
                    format_uptime(up)
                ));
            }

            let mut body = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(ui_rem(5.0))
                        .child(Icon::new(
                            source_icon,
                            13.0,
                            match source_tone {
                                Tone::Accent => ct.accent,
                                Tone::Success => ct.success,
                                Tone::Warning => ct.warning,
                                Tone::Danger => ct.danger,
                                Tone::Neutral => ct.text_muted,
                            },
                        ))
                        .child(
                            div()
                                .max_w(ui_rem(220.0))
                                .truncate()
                                .text_size(ui_rem(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .child(source_label),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(3.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(ui_rem(11.0))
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
                            .animated(false)
                            .motion(motion),
                        ),
                );

            if snapshot.mem_total_bytes > 0 {
                body = body.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(3.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .text_size(ui_rem(11.0))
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
                            .animated(false)
                            .motion(motion),
                        ),
                );
            }

            let mut details_col = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0));
            for part in detail_parts {
                details_col = details_col.child(
                    div()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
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
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .items_center()
                            .gap(ui_rem(6.0))
                            .child(
                                StatusDot::from_tone(Tone::Accent, ct)
                                    .size(7.0)
                                    .pulsing("telemetry-settings-collecting-dot", true)
                                    .motion(motion),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(11.5))
                                    .text_color(ct.text_muted)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(env.msg(TelemetryKey::StatusCollecting)),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(ui_rem(4.0))
                            .child(Icon::new(
                                source_icon,
                                12.0,
                                match source_tone {
                                    Tone::Accent => ct.accent,
                                    Tone::Success => ct.success,
                                    Tone::Warning => ct.warning,
                                    Tone::Danger => ct.danger,
                                    Tone::Neutral => ct.text_muted,
                                },
                            ))
                            .child(
                                div()
                                    .max_w(ui_rem(180.0))
                                    .truncate()
                                    .text_size(ui_rem(11.0))
                                    .text_color(ct.text_muted)
                                    .child(source_label),
                            ),
                    ),
            )
            .into_any_element(),
        TelemetryStatus::Unsupported => Banner::new(
            "telemetry-settings-unsupported",
            env.msg(TelemetryKey::StatusUnsupported),
            ct,
        )
        .title(source_label)
        .tone(Tone::Neutral)
        .icon(IconName::AlertCircle)
        .motion(motion)
        .into_any_element(),
        TelemetryStatus::Unavailable(reason) => Banner::new(
            "telemetry-settings-unavailable",
            format!("{} ({reason})", env.msg(TelemetryKey::StatusUnavailable)),
            ct,
        )
        .title(source_label)
        .tone(Tone::Warning)
        .icon(IconName::AlertCircle)
        .motion(motion)
        .into_any_element(),
    }
}
