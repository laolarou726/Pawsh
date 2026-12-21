//! GPUI 0.3 telemetry bar (`TopBar` / `BottomBar`) and compact status-bar segment renderer
//! supporting 4 configurable visual styles (`Compact`, `Bars`, `Detailed`, `Minimal`),
//! smoothly damped `ProgressBar` meters, and zero-reflow compact bar presence.

use crate::types::{
    TelemetryConfig, TelemetryPosition, TelemetrySnapshot, TelemetrySource, TelemetryStatus,
    TelemetryStyle, format_mem_pair, format_rate_compact, format_uptime,
};
use crate::{PLUGIN_ID, TAB_TELEMETRY, TelemetryUiMsg};
use gpui::{
    AnyElement, App, AppContext, Bounds, Element, ElementId, FontWeight, GlobalElementId, Hsla,
    InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled, Window, div, point, px,
};
use parking_lot::Mutex;
use pawsh_plugin_api::{HostAction, TerminalBarDock};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, ComponentTheme, ControlSize, Divider, IconButton, ProgressBar,
    StatusDot, Tone, TooltipView,
};
use pawsh_ui::motion::{
    MotionExt, MotionPolicy, PrepaintMotionElement, PresenceController, PresencePhase,
    TransitionPreset, lerp_hsla, with_hover_motion,
};
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, GlassTokens, HostActionSink, ICON_SM, IconName,
    ResolvedTheme, WorkspaceRenderView,
};
use std::rc::Rc;
use std::sync::Arc;

const TELEMETRY_BAR_HEIGHT: f32 = 28.0;
const PROGRESS_BAR_WIDTH: f32 = 44.0;
const PROGRESS_BAR_HEIGHT: f32 = 5.0;
const BAR_SLIDE_TRAVEL_PX: f32 = 10.0;

/// Effective frame [`MotionPolicy`] respecting `view.reduce_motion`.
#[inline]
pub(crate) fn effective_motion(view: &WorkspaceRenderView<'_>) -> MotionPolicy {
    view.effective_motion()
}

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

/// Maps utilization percentages to semantic component [`Tone`] thresholds
/// (`<65%` `Success`, `65..85%` `Warning`, `>=85%` `Danger`).
#[inline]
pub const fn usage_threshold_tone(pct: f32) -> Tone {
    if pct >= 85.0 {
        Tone::Danger
    } else if pct >= 65.0 {
        Tone::Warning
    } else {
        Tone::Success
    }
}

#[derive(Debug, Default)]
struct DockPresenceSlot {
    controller: Option<PresenceController>,
    last_config: Option<TelemetryConfig>,
    last_snapshot: Option<TelemetrySnapshot>,
}

/// Per-dock presence state enabling smooth enter & exit transitions when toggling telemetry
/// or relocating between `TopBar`, `BottomBar`, and `StatusBar`.
#[derive(Debug, Default)]
pub struct TelemetryBarPresence {
    top: DockPresenceSlot,
    bottom: DockPresenceSlot,
}

impl TelemetryBarPresence {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.top = DockPresenceSlot::default();
        self.bottom = DockPresenceSlot::default();
    }

    fn slot_mut(&mut self, dock: TerminalBarDock) -> &mut DockPresenceSlot {
        match dock {
            TerminalBarDock::Top => &mut self.top,
            TerminalBarDock::Bottom => &mut self.bottom,
        }
    }
}

struct TelemetryBarPresenceElement {
    id: ElementId,
    dock: TerminalBarDock,
    should_show: bool,
    motion: MotionPolicy,
    presence: Arc<Mutex<TelemetryBarPresence>>,
    render_fn: Option<Box<dyn FnOnce(PresencePhase, f32) -> AnyElement>>,
}

impl Element for TelemetryBarPresenceElement {
    type RequestLayoutState = AnyElement;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let now = cx.background_executor().now();
        let (phase, progress) = {
            let mut guard = self.presence.lock();
            let slot = guard.slot_mut(self.dock);
            let ctrl = slot
                .controller
                .get_or_insert_with(|| PresenceController::new(self.should_show, &self.motion));
            ctrl.sync_policy(&self.motion);
            ctrl.set_open_at(self.should_show, now);
            let _ = ctrl.tick_with_cx(window, cx, &self.motion, false);
            (ctrl.phase(), ctrl.clamped_value())
        };

        let render_fn = self
            .render_fn
            .take()
            .expect("TelemetryBarPresenceElement::request_layout called once");
        let mut el = if phase == PresencePhase::Hidden {
            div().into_any_element()
        } else {
            render_fn(phase, progress)
        };
        let layout_id = el.request_layout(window, cx);
        (layout_id, el)
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        element.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        element: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        element.paint(window, cx);
    }
}

/// Renders the dedicated Top or Bottom telemetry bar with stateful smooth enter & exit
/// presence (zero-reflow clipped prepaint slide+fade on `Ultra`/`Balanced`, instant 0-frame
/// snap on `LowEnd`/`Minimal`/`Off`).
pub fn render_telemetry_bar_with_presence(
    dock: TerminalBarDock,
    should_show: bool,
    presence: &Arc<Mutex<TelemetryBarPresence>>,
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let motion = effective_motion(view);
    let (render_cfg, render_snap) = {
        let mut guard = presence.lock();
        let slot = guard.slot_mut(dock);
        let ctrl = slot
            .controller
            .get_or_insert_with(|| PresenceController::new(should_show, &motion));

        if !should_show && !ctrl.is_visible() {
            return None;
        }

        if should_show {
            slot.last_config = Some(config.clone());
            slot.last_snapshot = Some(snapshot.clone());
            (config.clone(), snapshot.clone())
        } else {
            (
                slot.last_config.clone().unwrap_or_else(|| config.clone()),
                slot.last_snapshot
                    .clone()
                    .unwrap_or_else(|| snapshot.clone()),
            )
        }
    };

    let bar_div = build_telemetry_bar_div(dock, &render_cfg, &render_snap, view, motion, sink);
    let elem_id = ElementId::Name(
        match dock {
            TerminalBarDock::Top => "pawsh-telemetry-top-presence",
            TerminalBarDock::Bottom => "pawsh-telemetry-bottom-presence",
        }
        .into(),
    );

    Some(
        TelemetryBarPresenceElement {
            id: elem_id,
            dock,
            should_show,
            motion,
            presence: Arc::clone(presence),
            render_fn: Some(Box::new(move |_phase, progress| {
                let p = progress.clamp(0.0, 1.0);
                let travel = if motion.should_animate_panel() && motion.page_slide_motion {
                    BAR_SLIDE_TRAVEL_PX
                } else {
                    0.0
                };
                let offset_y = match dock {
                    TerminalBarDock::Top => -travel * (1.0 - p),
                    TerminalBarDock::Bottom => travel * (1.0 - p),
                };
                PrepaintMotionElement::new(bar_div.opacity(p), point(px(0.0), px(offset_y)), true)
                    .into_any_element()
            })),
        }
        .into_any_element(),
    )
}

/// Renders the dedicated Top or Bottom telemetry bar (`TerminalBarDock::Top | Bottom`).
pub fn render_telemetry_bar(
    dock: TerminalBarDock,
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let motion = effective_motion(view);
    let bar = build_telemetry_bar_div(dock, config, snapshot, view, motion, sink);
    let dy = match dock {
        TerminalBarDock::Top => -8.0,
        TerminalBarDock::Bottom => 8.0,
    };
    let enter_id = match dock {
        TerminalBarDock::Top => "pawsh-telemetry-top-enter",
        TerminalBarDock::Bottom => "pawsh-telemetry-bottom-enter",
    };
    bar.motion_enter(enter_id, &motion, TransitionPreset::Slide { dx: 0.0, dy })
}

fn build_telemetry_bar_div(
    dock: TerminalBarDock,
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui::Stateful<gpui::Div> {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let glass = GlassTokens::from_theme(theme);

    let mut left = div()
        .h_full()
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
            ct,
        ));
    }

    match &snapshot.status {
        TelemetryStatus::Ready => match config.style {
            TelemetryStyle::Compact => {
                left = append_compact_metrics(left, config, snapshot, view, theme);
            }
            TelemetryStyle::Bars => {
                left = append_bars_metrics(left, config, snapshot, view, theme, motion, false);
            }
            TelemetryStyle::Detailed => {
                left = append_bars_metrics(left, config, snapshot, view, theme, motion, true);
            }
            TelemetryStyle::Minimal => {
                left = append_minimal_metrics(left, config, snapshot, view, theme);
            }
        },
        TelemetryStatus::Collecting => {
            left = left
                .child(
                    StatusDot::from_tone(Tone::Accent, ct)
                        .size(6.0)
                        .pulsing("telemetry-bar-collecting-dot", true)
                        .motion(motion),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(ct.text_muted)
                        .truncate()
                        .whitespace_nowrap()
                        .child(view.t("telemetry.status.collecting").into_owned()),
                );
        }
        TelemetryStatus::Unsupported => {
            left = left
                .child(StatusDot::from_tone(Tone::Neutral, ct).size(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(ct.text_muted)
                        .truncate()
                        .whitespace_nowrap()
                        .child(view.t("telemetry.status.unsupported").into_owned()),
                );
        }
        TelemetryStatus::Unavailable(_) => {
            left = left
                .child(StatusDot::from_tone(Tone::Warning, ct).size(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .text_color(ct.warning)
                        .truncate()
                        .whitespace_nowrap()
                        .child(view.t("telemetry.status.unavailable").into_owned()),
                );
        }
    }

    // Right controls: subtle clickable style-cycle pill + settings icon button
    let style_label = view.t(config.style.i18n_key()).into_owned();
    let cycle_tooltip = view.t("telemetry.cmd.cycle_style").into_owned();
    let settings_tooltip = view.t("telemetry.cmd.open_settings").into_owned();
    let cycle_sink = Rc::clone(sink);
    let settings_sink = Rc::clone(sink);

    let right = div()
        .h_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .flex_shrink_0()
        .child(
            Button::new("telemetry-cycle-style", style_label, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .tooltip(cycle_tooltip)
                .motion(motion)
                .on_click(move |window, cx| {
                    cycle_sink(
                        HostAction::plugin_message(PLUGIN_ID, TelemetryUiMsg::CycleStyle),
                        window,
                        cx,
                    );
                }),
        )
        .child(
            div()
                .h(px(12.0))
                .flex_shrink_0()
                .child(Divider::vertical(ct).margin(1.0)),
        )
        .child(
            IconButton::new("telemetry-open-settings", IconName::Sliders, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM - 2.0)
                .radius(4.0)
                .tooltip(settings_tooltip)
                .motion(motion)
                .on_click(move |window, cx| {
                    settings_sink(
                        HostAction::OpenSettingsTab(TAB_TELEMETRY.to_string()),
                        window,
                        cx,
                    );
                }),
        );

    let mut bar = div()
        .id(match dock {
            TerminalBarDock::Top => "pawsh-telemetry-top-bar",
            TerminalBarDock::Bottom => "pawsh-telemetry-bottom-bar",
        })
        .relative()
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
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            glass.status_bar_bg,
            ct,
        ))
        .child(left)
        .child(right);

    bar = match dock {
        TerminalBarDock::Top => bar.border_b_1(),
        TerminalBarDock::Bottom => bar.border_t_1(),
    };

    bar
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
    let has_mem_metric = config.show_mem && snapshot.mem_total_bytes > 0;
    if snapshot.status == TelemetryStatus::Ready
        && !config.show_cpu
        && !has_mem_metric
        && !config.show_net
    {
        return Vec::new();
    }
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = effective_motion(view);
    let hover_bg = ct.control_hover;
    let active_bg = ct.control_active;
    let tooltip_text = SharedString::from(view.t("telemetry.cmd.open_settings").into_owned());
    let tooltip_ct = *ct;
    let click_sink = Rc::clone(sink);

    let mut children: Vec<AnyElement> = Vec::new();
    match &snapshot.status {
        TelemetryStatus::Ready => {
            let mut has_prev = false;
            if config.show_cpu {
                let cpu_tone = usage_threshold_tone(snapshot.cpu_usage_pct);
                let cpu_color = usage_threshold_color(snapshot.cpu_usage_pct, theme);
                let cpu_label = view.t("telemetry.metric.cpu").into_owned();
                if config.style == TelemetryStyle::Bars {
                    children.push(
                        render_mini_bar_metric(
                            "telemetry-status-cpu-bar",
                            cpu_label,
                            snapshot.cpu_usage_pct,
                            format!("{:.0}%", snapshot.cpu_usage_pct),
                            cpu_tone,
                            ct,
                            motion,
                        )
                        .into_any_element(),
                    );
                } else {
                    children.push(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cpu_color)
                            .child(format!("{cpu_label} {:.0}%", snapshot.cpu_usage_pct))
                            .into_any_element(),
                    );
                }
                has_prev = true;
            }
            if config.show_mem && snapshot.mem_total_bytes > 0 {
                let mem_pct = snapshot.mem_usage_pct();
                let mem_tone = usage_threshold_tone(mem_pct);
                let mem_label = view.t("telemetry.metric.mem").into_owned();
                let pair = format_mem_pair(snapshot.mem_used_bytes, snapshot.mem_total_bytes);
                if config.style == TelemetryStyle::Bars {
                    children.push(
                        render_mini_bar_metric(
                            "telemetry-status-mem-bar",
                            mem_label,
                            mem_pct,
                            pair,
                            mem_tone,
                            ct,
                            motion,
                        )
                        .into_any_element(),
                    );
                } else {
                    let text = if has_prev {
                        format!("· {mem_label} {pair}")
                    } else {
                        format!("{mem_label} {pair}")
                    };
                    children.push(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(11.0))
                            .text_color(ct.text_muted)
                            .child(text)
                            .into_any_element(),
                    );
                }
            }
            if config.show_net {
                children.push(
                    render_net_compact(
                        snapshot.net_rx_bytes_per_sec,
                        snapshot.net_tx_bytes_per_sec,
                        theme,
                    )
                    .into_any_element(),
                );
            }
        }
        TelemetryStatus::Collecting => {
            children.push(
                StatusDot::from_tone(Tone::Accent, ct)
                    .size(6.0)
                    .pulsing("telemetry-status-collecting-dot", true)
                    .motion(motion)
                    .into_any_element(),
            );
            children.push(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(ct.text_muted)
                    .child(view.t("telemetry.status.collecting").into_owned())
                    .into_any_element(),
            );
        }
        TelemetryStatus::Unsupported => {
            children.push(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(ct.text_muted)
                    .child("—")
                    .into_any_element(),
            );
        }
        TelemetryStatus::Unavailable(_) => {
            children.push(
                StatusDot::from_tone(Tone::Warning, ct)
                    .size(6.0)
                    .into_any_element(),
            );
            children.push(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .text_color(ct.warning)
                    .child(view.t("telemetry.status.unavailable").into_owned())
                    .into_any_element(),
            );
        }
    }

    let cluster = with_hover_motion("telemetry-status-hover", true, &motion, move |hover_t| {
        div()
            .id("telemetry-status-segment")
            .h(px(20.0))
            .px(px(6.0))
            .rounded(px(4.0))
            .bg(lerp_hsla(gpui::transparent_black(), hover_bg, hover_t))
            .flex_shrink_0()
            .whitespace_nowrap()
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .active(move |s| s.bg(active_bg))
            .tooltip(move |_window, cx| {
                let text = tooltip_text.clone();
                cx.new(move |_| TooltipView::new(text, None, &tooltip_ct, motion))
                    .into()
            })
            .on_click(move |_, window, cx| {
                click_sink(
                    HostAction::OpenSettingsTab(TAB_TELEMETRY.to_string()),
                    window,
                    cx,
                );
            })
            .children(children)
    });

    vec![cluster.into_any_element()]
}

fn render_source_badge(
    source: &TelemetrySource,
    style: TelemetryStyle,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
) -> AnyElement {
    let (icon, text, tone) = match source {
        TelemetrySource::Local => (
            IconName::Terminal,
            view.t("telemetry.badge.local").into_owned(),
            Tone::Neutral,
        ),
        TelemetrySource::Remote { host } => {
            let ssh_tag = view.t("telemetry.badge.ssh");
            let label = if style == TelemetryStyle::Detailed && !host.is_empty() {
                format!("{ssh_tag} · {host}")
            } else {
                ssh_tag.into_owned()
            };
            (IconName::Server, label, Tone::Accent)
        }
    };

    Badge::new(text, ct)
        .tone(tone)
        .size(ControlSize::Xs)
        .max_width(180.0)
        .icon(icon)
        .into_any_element()
}

fn append_compact_metrics(
    mut row: gpui::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
) -> gpui::Div {
    let ct = &theme.components;
    if config.show_cpu {
        let tone = usage_threshold_tone(snap.cpu_usage_pct);
        let label = view.t("telemetry.metric.cpu");
        row = row.child(
            Badge::new(format!("{label} {:.0}%", snap.cpu_usage_pct), ct)
                .tone(tone)
                .size(ControlSize::Xs),
        );
    }

    if config.show_mem && snap.mem_total_bytes > 0 {
        let tone = usage_threshold_tone(snap.mem_usage_pct());
        let label = view.t("telemetry.metric.mem");
        let pair = format_mem_pair(snap.mem_used_bytes, snap.mem_total_bytes);
        row = row.child(
            Badge::new(format!("{label} {pair}"), ct)
                .tone(tone)
                .size(ControlSize::Xs),
        );
    }

    if config.show_net {
        row = row.child(
            div()
                .h(px(17.0))
                .px(px(6.0))
                .rounded(px(ct.radius_xs))
                .bg(ct.pill_bg)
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
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .max_w(px(260.0))
                    .text_size(px(11.0))
                    .text_color(ct.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(model),
            );
        }
    }

    if config.show_load_uptime {
        row = append_load_uptime(row, snap, view, ct);
    }

    row
}

fn append_bars_metrics(
    mut row: gpui::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    detailed: bool,
) -> gpui::Div {
    let ct = &theme.components;
    if config.show_cpu {
        let tone = usage_threshold_tone(snap.cpu_usage_pct);
        let label = view.t("telemetry.metric.cpu").into_owned();
        row = row.child(render_mini_bar_metric(
            "telemetry-bar-cpu-progress",
            label,
            snap.cpu_usage_pct,
            format!("{:.0}%", snap.cpu_usage_pct),
            tone,
            ct,
            motion,
        ));
    }

    if config.show_mem && snap.mem_total_bytes > 0 {
        let pct = snap.mem_usage_pct();
        let tone = usage_threshold_tone(pct);
        let label = view.t("telemetry.metric.mem").into_owned();
        let val = format_mem_pair(snap.mem_used_bytes, snap.mem_total_bytes);
        row = row.child(render_mini_bar_metric(
            "telemetry-bar-mem-progress",
            label,
            pct,
            val,
            tone,
            ct,
            motion,
        ));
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
                    .flex_shrink(1.0)
                    .min_w(px(0.0))
                    .max_w(px(280.0))
                    .text_size(px(11.0))
                    .text_color(ct.text_muted)
                    .whitespace_nowrap()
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
                    .text_color(ct.text_muted)
                    .child(format!("·  {cores_tag}")),
            );
        }
    }

    if config.show_load_uptime {
        row = append_load_uptime(row, snap, view, ct);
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
            .text_color(theme.components.text_muted)
            .whitespace_nowrap()
            .truncate()
            .child(parts.join("  ·  ")),
    );
    row
}

fn append_load_uptime(
    mut row: gpui::Div,
    snap: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    ct: &ComponentTheme,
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
                .text_color(ct.text_muted)
                .child(parts.join("  ·  ")),
        );
    }
    row
}

fn render_mini_bar_metric(
    bar_id: &'static str,
    label: String,
    pct: f32,
    value_text: String,
    tone: Tone,
    ct: &ComponentTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let frac = (pct / 100.0).clamp(0.0, 1.0);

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
                .text_color(ct.text_muted)
                .child(label),
        )
        .child(
            div().w(px(PROGRESS_BAR_WIDTH)).flex_shrink_0().child(
                ProgressBar::new(bar_id, frac, ct)
                    .height(PROGRESS_BAR_HEIGHT)
                    .tone(tone)
                    .motion(motion),
            ),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(ct.text)
                .child(value_text),
        )
        .into_any_element()
}

fn render_net_compact(rx_bps: u64, tx_bps: u64, theme: &ResolvedTheme) -> AnyElement {
    let ct = &theme.components;
    let rx_color = if rx_bps > 0 {
        ct.success
    } else {
        ct.text_muted
    };
    let tx_color = if tx_bps > 0 { ct.accent } else { ct.text_muted };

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_threshold_tone_maps_semantic_bands_cleanly() {
        assert_eq!(usage_threshold_tone(0.0), Tone::Success);
        assert_eq!(usage_threshold_tone(64.9), Tone::Success);
        assert_eq!(usage_threshold_tone(65.0), Tone::Warning);
        assert_eq!(usage_threshold_tone(84.9), Tone::Warning);
        assert_eq!(usage_threshold_tone(85.0), Tone::Danger);
        assert_eq!(usage_threshold_tone(100.0), Tone::Danger);
    }

    #[test]
    fn telemetry_bar_presence_degrades_cleanly_on_low_end_and_off() {
        let mut presence = TelemetryBarPresence::new();
        let low_end = MotionPolicy::low_end();
        assert!(!low_end.should_animate_panel());
        assert!(!low_end.should_animate_control());

        let slot = presence.slot_mut(TerminalBarDock::Top);
        let ctrl = slot
            .controller
            .get_or_insert_with(|| PresenceController::new(false, &low_end));
        ctrl.set_open(true);
        assert!(ctrl.is_visible());
        assert!(!ctrl.is_animating());
        assert_eq!(ctrl.phase(), PresencePhase::Entered);

        presence.reset();
        assert!(presence.top.controller.is_none());
        assert!(presence.bottom.controller.is_none());
    }
}
