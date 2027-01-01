//! GPUI 0.3 telemetry bar (`TopBar` / `BottomBar`) and compact status-bar segment renderer
//! supporting 4 configurable visual styles (`Compact`, `Bars`, `Detailed`, `Minimal`),
//! smoothly damped `ProgressBar` meters, and zero-reflow compact bar presence.

use crate::collector::TelemetrySharedState;
use crate::i18n::TelemetryKey;
use crate::types::{
    TelemetryConfig, TelemetryPosition, TelemetrySnapshot, TelemetrySource, TelemetryStatus,
    TelemetryStyle, format_mem_pair, format_rate_compact, format_uptime,
};
use crate::{PLUGIN_ID, TAB_TELEMETRY, TelemetryUiMsg};
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, Context, Element, ElementId, FontWeight, GlobalElementId,
    Hsla, InspectorElementId, InteractiveElement, IntoElement, LayoutId, ParentElement, Pixels,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, point, px,
};
use parking_lot::Mutex;
use pawsh_core::{FormattedMessage, I18nSnapshot};
use pawsh_plugin_api::{HostAction, PluginActions, TerminalBarDock};
use pawsh_ui::components::{
    Button, ButtonVariant, ComponentTheme, ControlSize, DensityMetrics, Divider, Icon, IconButton,
    ProgressBar, StatusDot, Tone, TooltipView, UiScale,
};
use pawsh_ui::motion::{
    MotionExt, MotionPolicy, PrepaintMotionElement, PresenceController, PresencePhase,
    TransitionPreset, lerp_hsla, with_hover_motion,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{
    AcrylicBackdrop, AcrylicSurfaceKind, ChromeLayoutState, ChromeMetrics, HostActionSink,
    I18nUiExt, ICON_SM, IconName, ResolvedTheme, WorkspaceRenderView,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);
const PROGRESS_BAR_WIDTH: f32 = 44.0;
const PROGRESS_BAR_HEIGHT: f32 = 5.0;
const BAR_SLIDE_TRAVEL_PX: f32 = 10.0;

/// Effective frame [`MotionPolicy`] respecting `view.reduce_motion`.
#[inline]
pub(crate) fn effective_motion(view: &WorkspaceRenderView<'_>) -> MotionPolicy {
    view.effective_motion()
}

/// Borrowed UI context needed by telemetry bar / status / live-card renderers so leaf GPUI
/// entities can re-render independently without holding a `&WorkspaceRenderView<'_>`.
#[derive(Clone, Copy)]
pub(crate) struct TelemetryRenderEnv<'a> {
    pub theme: &'a ResolvedTheme,
    pub i18n: &'a I18nSnapshot,
    pub motion: MotionPolicy,
    pub chrome_layout: ChromeLayoutState,
}

impl<'a> TelemetryRenderEnv<'a> {
    #[inline]
    pub(crate) fn from_view(view: &'a WorkspaceRenderView<'a>) -> Self {
        Self {
            theme: view.theme.as_ref(),
            i18n: view.i18n.as_ref(),
            motion: effective_motion(view),
            chrome_layout: view.chrome_layout,
        }
    }

    #[inline]
    pub(crate) fn msg(&self, key: TelemetryKey) -> SharedString {
        I18nUiExt::msg(self.i18n, key)
    }

    #[inline]
    pub(crate) fn fmt<const N: usize>(
        &self,
        msg: FormattedMessage<'_, TelemetryKey, N>,
    ) -> SharedString {
        I18nUiExt::fmt(self.i18n, msg)
    }

    #[inline]
    pub(crate) fn scale(&self) -> UiScale {
        self.theme.components.scale()
    }

    #[inline]
    pub(crate) fn density(&self) -> &DensityMetrics {
        &self.theme.components.metrics
    }

    #[inline]
    pub(crate) const fn chrome_metrics(&self) -> &'static ChromeMetrics {
        self.chrome_layout.metrics()
    }
}

/// Cheaply cloned UI-thread context shared between `TelemetryUiPlugin` and its isolated leaf
/// GPUI entities (`TelemetryBarLeafView`, `TelemetryStatusLeafView`, `TelemetrySettingsLiveLeafView`).
#[derive(Clone)]
pub(crate) struct TelemetryLeafCtx {
    pub theme: Arc<ResolvedTheme>,
    pub i18n: Arc<I18nSnapshot>,
    pub motion: MotionPolicy,
    pub chrome_layout: ChromeLayoutState,
    pub sink: HostActionSink,
    pub should_show: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TelemetryLeafRenderKey {
    pub theme_gen: u64,
    pub i18n_rev: u64,
    pub motion: MotionPolicy,
    pub chrome_layout: ChromeLayoutState,
    pub should_show: bool,
}

impl TelemetryLeafCtx {
    #[inline]
    pub(crate) fn from_view(
        view: &WorkspaceRenderView<'_>,
        sink: &HostActionSink,
        should_show: bool,
    ) -> Self {
        Self {
            theme: Arc::clone(view.theme),
            i18n: Arc::clone(view.i18n),
            motion: effective_motion(view),
            chrome_layout: view.chrome_layout,
            sink: Rc::clone(sink),
            should_show,
        }
    }

    #[inline]
    pub(crate) fn render_key(&self) -> TelemetryLeafRenderKey {
        TelemetryLeafRenderKey {
            theme_gen: self.theme.theme_gen,
            i18n_rev: self.i18n.revision(),
            motion: self.motion,
            chrome_layout: self.chrome_layout,
            should_show: self.should_show,
        }
    }

    #[inline]
    pub(crate) fn as_env(&self) -> TelemetryRenderEnv<'_> {
        TelemetryRenderEnv {
            theme: self.theme.as_ref(),
            i18n: self.i18n.as_ref(),
            motion: self.motion,
            chrome_layout: self.chrome_layout,
        }
    }
}

/// Builds the fixed outer `StyleRefinement` used to wrap [`TelemetryBarLeafView`] with GPUI's
/// `.cached(...)` boundary so non-telemetry workbench repaints reuse the bar's GPU scene directly.
#[inline]
pub(crate) fn telemetry_bar_cached_style(density: &DensityMetrics) -> gpui_kit::StyleRefinement {
    let mut style = gpui_kit::StyleRefinement::default();
    style.size.width = Some(gpui_kit::relative(1.0).into());
    style.size.height = Some(ui_rem(density.accessory_bar_h).into());
    style.flex_shrink = Some(0.0);
    style
}

/// Dedicated GPUI leaf view isolating Top/Bottom telemetry bar repaints from `PawshWorkbench`.
///
/// Sample updates call `cx.notify(entity_id)` on this lightweight leaf view instead of
/// `window.refresh()`, avoiding full workbench / tab / terminal / minimap / overlay re-renders.
pub struct TelemetryBarLeafView {
    dock: TerminalBarDock,
    shared: Arc<TelemetrySharedState>,
    presence: Arc<Mutex<TelemetryBarPresence>>,
    ctx: Rc<RefCell<Option<TelemetryLeafCtx>>>,
    _activation_sub: Option<Subscription>,
}

impl TelemetryBarLeafView {
    pub(crate) fn new(
        dock: TerminalBarDock,
        shared: Arc<TelemetrySharedState>,
        presence: Arc<Mutex<TelemetryBarPresence>>,
        ctx: Rc<RefCell<Option<TelemetryLeafCtx>>>,
        observe_window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Self {
        let activation_sub = observe_window.map(|window| {
            shared.set_window_focused(window.is_window_active());
            cx.observe_window_activation(window, |this, window, _cx| {
                this.shared.set_window_focused(window.is_window_active());
            })
        });
        Self {
            dock,
            shared,
            presence,
            ctx,
            _activation_sub: activation_sub,
        }
    }
}

impl Render for TelemetryBarLeafView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ctx) = self.ctx.borrow().clone() else {
            return div().into_any_element();
        };
        let cfg = self.shared.config();
        let snap = self.shared.current_snapshot();
        let env = ctx.as_env();
        let should_show =
            ctx.should_show && cfg.enabled && cfg.position.as_dock() == Some(self.dock);
        render_telemetry_bar_with_presence_env(
            self.dock,
            should_show,
            &self.presence,
            &cfg,
            &snap,
            &env,
            &ctx.sink,
        )
        .unwrap_or_else(|| div().into_any_element())
    }
}

/// Dedicated GPUI leaf view isolating `StatusBar` telemetry segment repaints from `PawshWorkbench`.
pub struct TelemetryStatusLeafView {
    shared: Arc<TelemetrySharedState>,
    ctx: Rc<RefCell<Option<TelemetryLeafCtx>>>,
}

impl TelemetryStatusLeafView {
    pub(crate) fn new(
        shared: Arc<TelemetrySharedState>,
        ctx: Rc<RefCell<Option<TelemetryLeafCtx>>>,
    ) -> Self {
        Self { shared, ctx }
    }
}

impl Render for TelemetryStatusLeafView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let Some(ctx) = self.ctx.borrow().clone() else {
            return div().into_any_element();
        };
        let cfg = self.shared.config();
        let snap = self.shared.current_snapshot();
        let env = ctx.as_env();
        render_status_bar_segments_env(&cfg, &snap, &env, &ctx.sink)
            .into_iter()
            .next()
            .unwrap_or_else(|| div().into_any_element())
    }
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

    pub(crate) fn is_dock_visible(&self, dock: TerminalBarDock) -> bool {
        let slot = match dock {
            TerminalBarDock::Top => &self.top,
            TerminalBarDock::Bottom => &self.bottom,
        };
        slot.controller
            .as_ref()
            .is_some_and(PresenceController::is_visible)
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
    let env = TelemetryRenderEnv::from_view(view);
    render_telemetry_bar_with_presence_env(
        dock,
        should_show,
        presence,
        config,
        snapshot,
        &env,
        sink,
    )
}

pub(crate) fn render_telemetry_bar_with_presence_env(
    dock: TerminalBarDock,
    should_show: bool,
    presence: &Arc<Mutex<TelemetryBarPresence>>,
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
    sink: &HostActionSink,
) -> Option<AnyElement> {
    let motion = env.motion;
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

    let bar_div = build_telemetry_bar_div(dock, &render_cfg, &render_snap, env, motion, sink);
    let scale = env.scale();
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
                PrepaintMotionElement::new(
                    bar_div.opacity(p),
                    point(px(0.0), scale.to_px(offset_y)),
                    true,
                )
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
    let env = TelemetryRenderEnv::from_view(view);
    let motion = env.motion;
    let bar = build_telemetry_bar_div(dock, config, snapshot, &env, motion, sink);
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
    env: &TelemetryRenderEnv<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> gpui_kit::Stateful<gpui_kit::Div> {
    let theme = env.theme;
    let ct = &theme.components;
    let density = env.density();

    let mut left = div()
        .h_full()
        .flex_1()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(8.0))
        .min_w(ui_rem(0.0))
        .overflow_hidden();

    // Source badge (`LOCAL` / `SSH · host`)
    if config.style != TelemetryStyle::Minimal {
        left = left.child(render_source_badge(&snapshot.source, config.style, env, ct));
    }

    match &snapshot.status {
        TelemetryStatus::Ready => match config.style {
            TelemetryStyle::Compact => {
                left = append_compact_metrics(left, config, snapshot, env, theme);
            }
            TelemetryStyle::Bars => {
                left = append_bars_metrics(left, config, snapshot, env, theme, motion, false);
            }
            TelemetryStyle::Detailed => {
                left = append_bars_metrics(left, config, snapshot, env, theme, motion, true);
            }
            TelemetryStyle::Minimal => {
                left = append_minimal_metrics(left, config, snapshot, env, theme);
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
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(ct.text_muted)
                        .truncate()
                        .whitespace_nowrap()
                        .child(env.msg(TelemetryKey::StatusCollecting)),
                );
        }
        TelemetryStatus::Unsupported => {
            left = left.child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .truncate()
                    .whitespace_nowrap()
                    .child(env.msg(TelemetryKey::StatusUnsupported)),
            );
        }
        TelemetryStatus::Unavailable(_) => {
            left = left
                .child(StatusDot::from_tone(Tone::Warning, ct).size(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(ct.warning)
                        .truncate()
                        .whitespace_nowrap()
                        .child(env.msg(TelemetryKey::StatusUnavailable)),
                );
        }
    }

    // Right controls: subtle clickable style-cycle pill + settings icon button
    let style_label = env.msg(config.style.message_key());
    let cycle_tooltip = env.msg(TelemetryKey::CmdCycleStyle);
    let settings_tooltip = env.msg(TelemetryKey::CmdOpenSettings);
    let cycle_sink = Rc::clone(sink);
    let settings_sink = Rc::clone(sink);

    let right = div()
        .h_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(4.0))
        .flex_shrink_0()
        .child(
            Button::new("telemetry-cycle-style", style_label, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .tooltip(cycle_tooltip)
                .motion(motion)
                .on_click(move |window, cx| {
                    cycle_sink(ACTIONS.message(TelemetryUiMsg::CycleStyle), window, cx);
                }),
        )
        .child(
            div()
                .h(ui_rem(12.0))
                .flex_shrink_0()
                .child(Divider::vertical(ct).margin(1.0)),
        )
        .child(
            IconButton::new("telemetry-open-settings", IconName::Sliders, ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon_size(ICON_SM - 2.0)
                .radius(ct.radius_xs)
                .tooltip(settings_tooltip)
                .motion(motion)
                .on_click(move |window, cx| {
                    settings_sink(HostAction::open_settings_tab(TAB_TELEMETRY), window, cx);
                }),
        );

    let mut bar = div()
        .id(match dock {
            TerminalBarDock::Top => "pawsh-telemetry-top-bar",
            TerminalBarDock::Bottom => "pawsh-telemetry-bottom-bar",
        })
        .relative()
        .h(ui_rem(density.accessory_bar_h))
        .w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .px(ui_rem(10.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(10.0))
        .bg(theme.status_bar_bg)
        .border_color(theme.divider_hairline)
        .child(AcrylicBackdrop::new(
            AcrylicSurfaceKind::DockedPanel,
            theme.status_bar_bg,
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

/// Formats the CPU model (and optional core count) label when `show_cpu_model` is enabled.
///
/// Matches the dedicated telemetry bar: `Detailed` appends the localized core count (or shows
/// the core count alone if the brand string is empty), while other styles show the compacted
/// CPU model name when non-empty.
pub(crate) fn format_cpu_model_label(
    short_model: &str,
    detailed: bool,
    cores_tag: Option<&str>,
) -> Option<String> {
    let cores = cores_tag.filter(|c| detailed && !c.is_empty());
    if short_model.is_empty() {
        cores.map(ToString::to_string)
    } else if let Some(cores) = cores {
        Some(format!("{short_model} ({cores})"))
    } else {
        Some(short_model.to_string())
    }
}

/// Returns `true` when the status-bar telemetry segment has at least one ready metric to render.
pub(crate) fn status_bar_has_visible_ready_metric(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
) -> bool {
    let has_mem_metric = config.show_mem && snapshot.mem_total_bytes > 0;
    let has_cpu_model = config.show_cpu_model
        && (!snapshot.short_cpu_model().is_empty()
            || (config.style == TelemetryStyle::Detailed && snapshot.cpu_cores > 0));
    config.show_cpu || has_mem_metric || config.show_net || has_cpu_model
}

fn status_bar_cpu_model_label(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
) -> Option<String> {
    if !config.show_cpu_model {
        return None;
    }
    let detailed = config.style == TelemetryStyle::Detailed;
    let cores_tag = (detailed && snapshot.cpu_cores > 0)
        .then(|| env.fmt(TelemetryKey::metric_cores(snapshot.cpu_cores)));
    format_cpu_model_label(&snapshot.short_cpu_model(), detailed, cores_tag.as_deref())
}

/// Renders compact telemetry segments embedded inside `pawsh.status_bar` (`TelemetryPosition::StatusBar`).
pub fn render_status_bar_segments(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    let env = TelemetryRenderEnv::from_view(view);
    render_status_bar_segments_env(config, snapshot, &env, sink)
}

pub(crate) fn render_status_bar_segments_env(
    config: &TelemetryConfig,
    snapshot: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
    sink: &HostActionSink,
) -> Vec<AnyElement> {
    if !config.enabled || config.position != TelemetryPosition::StatusBar {
        return Vec::new();
    }
    if snapshot.status == TelemetryStatus::Ready
        && !status_bar_has_visible_ready_metric(config, snapshot)
    {
        return Vec::new();
    }
    let theme = env.theme;
    let ct = &theme.components;
    let motion = env.motion;
    let hover_bg = ct.control_hover;
    let active_bg = ct.control_active;
    let tooltip_text = env.msg(TelemetryKey::CmdOpenSettings);
    let tooltip_ct = *ct;
    let click_sink = Rc::clone(sink);

    let mut children: Vec<AnyElement> = Vec::new();
    match &snapshot.status {
        TelemetryStatus::Ready => {
            let mut has_prev = false;
            if config.show_cpu {
                let cpu_tone = usage_threshold_tone(snapshot.cpu_usage_pct);
                let cpu_color = usage_threshold_color(snapshot.cpu_usage_pct, theme);
                let cpu_label = env.msg(TelemetryKey::MetricCpu);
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
                            .text_size(ui_rem(11.0))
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
                let mem_label = env.msg(TelemetryKey::MetricMem);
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
                            .text_size(ui_rem(11.0))
                            .text_color(ct.text_muted)
                            .child(text)
                            .into_any_element(),
                    );
                }
                has_prev = true;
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
                has_prev = true;
            }
            if let Some(model_label) = status_bar_cpu_model_label(config, snapshot, env) {
                let text = if has_prev {
                    format!("· {model_label}")
                } else {
                    model_label
                };
                let text_size = if config.style == TelemetryStyle::Bars {
                    ui_rem(10.5)
                } else {
                    ui_rem(11.0)
                };
                children.push(
                    div()
                        .flex_shrink(1.0)
                        .min_w(ui_rem(0.0))
                        .max_w(ui_rem(220.0))
                        .text_size(text_size)
                        .text_color(ct.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(text)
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
                    .text_size(ui_rem(10.5))
                    .text_color(ct.text_muted)
                    .child(env.msg(TelemetryKey::StatusCollecting))
                    .into_any_element(),
            );
        }
        TelemetryStatus::Unsupported => {
            children.push(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(ui_rem(10.5))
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
                    .text_size(ui_rem(10.5))
                    .text_color(ct.warning)
                    .child(env.msg(TelemetryKey::StatusUnavailable))
                    .into_any_element(),
            );
        }
    }

    let segment_h = env.chrome_metrics().status_segment_h;
    let radius_xs = ct.radius_xs;
    let cluster = with_hover_motion("telemetry-status-hover", true, &motion, move |hover_t| {
        div()
            .id("telemetry-status-segment")
            .h(ui_rem(segment_h))
            .px(ui_rem(6.0))
            .rounded(ui_rem(radius_xs))
            .bg(lerp_hsla(gpui_kit::transparent_black(), hover_bg, hover_t))
            .flex_shrink(1.0)
            .min_w(ui_rem(0.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(6.0))
            .active(move |s| s.bg(active_bg))
            .tooltip(move |_window, cx| {
                let text = tooltip_text.clone();
                cx.new(move |_| TooltipView::new(text, None, &tooltip_ct, motion))
                    .into()
            })
            .on_click(move |_, window, cx| {
                click_sink(HostAction::open_settings_tab(TAB_TELEMETRY), window, cx);
            })
            .children(children)
    });

    vec![cluster.into_any_element()]
}

fn render_source_badge(
    source: &TelemetrySource,
    style: TelemetryStyle,
    env: &TelemetryRenderEnv<'_>,
    ct: &ComponentTheme,
) -> AnyElement {
    let (icon, text, tone): (IconName, SharedString, Tone) = match source {
        TelemetrySource::Local => (
            IconName::Cpu,
            env.msg(TelemetryKey::BadgeLocal),
            Tone::Neutral,
        ),
        TelemetrySource::Remote { host } => {
            let ssh_tag = env.msg(TelemetryKey::BadgeSsh);
            let label = if style == TelemetryStyle::Detailed && !host.is_empty() {
                SharedString::from(format!("{ssh_tag} · {host}"))
            } else {
                ssh_tag
            };
            (IconName::Server, label, Tone::Accent)
        }
    };

    let fg = match tone {
        Tone::Accent => ct.accent,
        Tone::Success => ct.success,
        Tone::Warning => ct.warning,
        Tone::Danger => ct.danger,
        Tone::Neutral => ct.text_muted,
    };
    div()
        .flex_shrink_0()
        .max_w(ui_rem(180.0))
        .flex()
        .items_center()
        .gap(ui_rem(4.0))
        .text_size(ui_rem(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .child(Icon::new(icon, 11.5, fg))
        .child(div().truncate().child(text))
        .into_any_element()
}

fn tone_fg(tone: Tone, ct: &ComponentTheme) -> Hsla {
    match tone {
        Tone::Accent => ct.accent,
        Tone::Success => ct.success,
        Tone::Warning => ct.warning,
        Tone::Danger => ct.danger,
        Tone::Neutral => ct.text_muted,
    }
}

fn append_compact_metrics(
    mut row: gpui_kit::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
    theme: &ResolvedTheme,
) -> gpui_kit::Div {
    let ct = &theme.components;
    let mut has_item = false;
    let push_sep = |r: gpui_kit::Div, has: &mut bool| {
        if *has {
            r.child(
                div()
                    .flex_shrink_0()
                    .text_size(ui_rem(10.5))
                    .text_color(ct.text_muted)
                    .child("·"),
            )
        } else {
            *has = true;
            r
        }
    };

    if config.show_cpu {
        row = push_sep(row, &mut has_item);
        let tone = usage_threshold_tone(snap.cpu_usage_pct);
        let label = env.msg(TelemetryKey::MetricCpu);
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone_fg(tone, ct))
                .child(format!("{label} {:.0}%", snap.cpu_usage_pct)),
        );
    }

    if config.show_mem && snap.mem_total_bytes > 0 {
        row = push_sep(row, &mut has_item);
        let tone = usage_threshold_tone(snap.mem_usage_pct());
        let label = env.msg(TelemetryKey::MetricMem);
        let pair = format_mem_pair(snap.mem_used_bytes, snap.mem_total_bytes);
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(tone_fg(tone, ct))
                .child(format!("{label} {pair}")),
        );
    }

    if config.show_net {
        row = push_sep(row, &mut has_item);
        row = row.child(
            div()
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
                    .min_w(ui_rem(0.0))
                    .max_w(ui_rem(260.0))
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(model),
            );
        }
    }

    if config.show_load_uptime {
        row = append_load_uptime(row, snap, env, ct);
    }

    row
}

fn append_bars_metrics(
    mut row: gpui_kit::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    detailed: bool,
) -> gpui_kit::Div {
    let ct = &theme.components;
    if config.show_cpu {
        let tone = usage_threshold_tone(snap.cpu_usage_pct);
        let label = env.msg(TelemetryKey::MetricCpu);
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
        let label = env.msg(TelemetryKey::MetricMem);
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
                let cores_tag = env.fmt(TelemetryKey::metric_cores(snap.cpu_cores));
                format!("·  {model} ({cores_tag})")
            } else {
                format!("·  {model}")
            };
            row = row.child(
                div()
                    .flex_shrink(1.0)
                    .min_w(ui_rem(0.0))
                    .max_w(ui_rem(280.0))
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .whitespace_nowrap()
                    .truncate()
                    .child(label),
            );
        } else if detailed && snap.cpu_cores > 0 {
            let cores_tag = env.fmt(TelemetryKey::metric_cores(snap.cpu_cores));
            row = row.child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(format!("·  {cores_tag}")),
            );
        }
    }

    if config.show_load_uptime {
        row = append_load_uptime(row, snap, env, ct);
    }

    row
}

fn append_minimal_metrics(
    mut row: gpui_kit::Div,
    config: &TelemetryConfig,
    snap: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
    theme: &ResolvedTheme,
) -> gpui_kit::Div {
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
                env.msg(TelemetryKey::MetricUp),
                format_uptime(up)
            ));
        }
    }

    row = row.child(
        div()
            .flex_1()
            .min_w(ui_rem(0.0))
            .text_size(ui_rem(11.0))
            .text_color(theme.components.text_muted)
            .whitespace_nowrap()
            .truncate()
            .child(parts.join("  ·  ")),
    );
    row
}

fn append_load_uptime(
    mut row: gpui_kit::Div,
    snap: &TelemetrySnapshot,
    env: &TelemetryRenderEnv<'_>,
    ct: &ComponentTheme,
) -> gpui_kit::Div {
    let mut parts: Vec<String> = Vec::with_capacity(2);
    if let Some((l1, l5, l15)) = snap.load_avg {
        let load_lbl = env.msg(TelemetryKey::MetricLoad);
        parts.push(format!("{load_lbl} {l1:.2} {l5:.2} {l15:.2}"));
    }
    if let Some(up) = snap.uptime_secs {
        let up_lbl = env.msg(TelemetryKey::MetricUp);
        parts.push(format!("{up_lbl} {}", format_uptime(up)));
    }
    if !parts.is_empty() {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.5))
                .text_color(ct.text_muted)
                .child(parts.join("  ·  ")),
        );
    }
    row
}

fn render_mini_bar_metric(
    bar_id: &'static str,
    label: impl Into<SharedString>,
    pct: f32,
    value_text: String,
    tone: Tone,
    ct: &ComponentTheme,
    motion: MotionPolicy,
) -> AnyElement {
    let frac = (pct / 100.0).clamp(0.0, 1.0);
    let label = label.into();

    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(5.0))
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ct.text_muted)
                .child(label),
        )
        .child(
            div().w(ui_rem(PROGRESS_BAR_WIDTH)).flex_shrink_0().child(
                ProgressBar::new(bar_id, frac, ct)
                    .height(PROGRESS_BAR_HEIGHT)
                    .tone(tone)
                    .animated(false)
                    .motion(motion),
            ),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.5))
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
        .gap(ui_rem(6.0))
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rx_color)
                .child(format!("↓{}", format_rate_compact(rx_bps))),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(ui_rem(10.5))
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

    #[test]
    fn format_cpu_model_label_handles_styles_and_missing_fields() {
        assert_eq!(
            format_cpu_model_label("Intel Core i9-13900K", false, Some("24C")),
            Some("Intel Core i9-13900K".to_string())
        );
        assert_eq!(
            format_cpu_model_label("Intel Core i9-13900K", true, Some("24C")),
            Some("Intel Core i9-13900K (24C)".to_string())
        );
        assert_eq!(
            format_cpu_model_label("Intel Core i9-13900K", true, None),
            Some("Intel Core i9-13900K".to_string())
        );
        assert_eq!(
            format_cpu_model_label("", true, Some("24C")),
            Some("24C".to_string())
        );
        assert_eq!(format_cpu_model_label("", false, Some("24C")), None);
        assert_eq!(format_cpu_model_label("", true, None), None);
    }

    #[test]
    fn status_bar_visible_ready_metric_includes_cpu_model_only_configs() {
        let mut snap = TelemetrySnapshot::collecting(TelemetrySource::Local);
        snap.status = TelemetryStatus::Ready;
        snap.cpu_model = "AMD Ryzen 9 7950X 16-Core Processor".to_string();
        snap.cpu_cores = 16;

        let mut cfg = TelemetryConfig {
            enabled: true,
            position: TelemetryPosition::StatusBar,
            style: TelemetryStyle::Bars,
            show_cpu: false,
            show_mem: false,
            show_net: false,
            show_cpu_model: true,
            ..TelemetryConfig::default()
        };

        // Visible when only CPU model is turned on and model is populated
        assert!(status_bar_has_visible_ready_metric(&cfg, &snap));

        // Hidden when CPU model is turned off and no other metric is enabled
        cfg.show_cpu_model = false;
        assert!(!status_bar_has_visible_ready_metric(&cfg, &snap));

        // With empty model string, non-Detailed style hides it, Detailed still shows core count
        cfg.show_cpu_model = true;
        snap.cpu_model.clear();
        assert!(!status_bar_has_visible_ready_metric(&cfg, &snap));
        cfg.style = TelemetryStyle::Detailed;
        assert!(status_bar_has_visible_ready_metric(&cfg, &snap));
    }

    #[gpui_kit::test]
    fn telemetry_bar_leaf_isolates_cached_siblings_and_schedules_zero_progress_spring_rafs(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{Entity, StyleRefinement, relative, size};
        use pawsh_core::{I18nRegistry, Locale, SurfaceStyle, ThemePalette};
        use pawsh_ui::host_action_sink;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CachedSiblingPane {
            renders: Arc<AtomicUsize>,
        }
        impl Render for CachedSiblingPane {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.renders.fetch_add(1, Ordering::SeqCst);
                div().size_full()
            }
        }

        struct ParentHost {
            sibling: Entity<CachedSiblingPane>,
            leaf: Entity<TelemetryBarLeafView>,
            bar_style: StyleRefinement,
            sibling_style: StyleRefinement,
        }
        impl Render for ParentHost {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(self.leaf.clone().cached(self.bar_style.clone()))
                    .child(self.sibling.clone().cached(self.sibling_style.clone()))
            }
        }

        let i18n_reg = I18nRegistry::new();
        i18n_reg.register_bundles(
            &pawsh_core::PluginId::from(PLUGIN_ID),
            crate::TELEMETRY_BUNDLES,
        );
        i18n_reg.set_locale(Locale::En);
        let i18n = i18n_reg.snapshot();
        let theme = Arc::new(ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::core_opaque(),
        ));
        let bar_style = telemetry_bar_cached_style(&theme.components.metrics);
        let mut sibling_style = StyleRefinement::default();
        sibling_style.size.width = Some(relative(1.0).into());
        sibling_style.size.height = Some(px(80.0).into());

        let shared = Arc::new(TelemetrySharedState::new());
        let snap1 = TelemetrySnapshot {
            source: TelemetrySource::Local,
            cpu_usage_pct: 12.0,
            cpu_model: "Intel Core i5-8250U".to_string(),
            cpu_cores: 8,
            mem_used_bytes: 4_000_000_000,
            mem_total_bytes: 16_000_000_000,
            net_rx_bytes_per_sec: 10_000,
            net_tx_bytes_per_sec: 2_000,
            load_avg: None,
            uptime_secs: Some(3600),
            status: TelemetryStatus::Ready,
        };
        assert!(shared.publish_local_for_bench(snap1.clone()));

        let presence = Arc::new(Mutex::new(TelemetryBarPresence::new()));
        let ctx_cell = Rc::new(RefCell::new(Some(TelemetryLeafCtx {
            theme,
            i18n,
            motion: MotionPolicy::ultra(),
            chrome_layout: ChromeLayoutState::default(),
            sink: host_action_sink(|_, _, _| {}),
            should_show: true,
        })));

        let sibling_renders = Arc::new(AtomicUsize::new(0));
        let leaf_holder: Rc<RefCell<Option<Entity<TelemetryBarLeafView>>>> =
            Rc::new(RefCell::new(None));
        let window = cx.open_window(size(px(800.0), px(120.0)), {
            let shared = Arc::clone(&shared);
            let presence = Arc::clone(&presence);
            let ctx_cell = Rc::clone(&ctx_cell);
            let sibling_renders = Arc::clone(&sibling_renders);
            let leaf_holder = Rc::clone(&leaf_holder);
            move |window, cx| {
                let sibling = cx.new(|_| CachedSiblingPane {
                    renders: sibling_renders,
                });
                let leaf = cx.new(|cx| {
                    TelemetryBarLeafView::new(
                        TerminalBarDock::Top,
                        shared,
                        presence,
                        ctx_cell,
                        Some(window),
                        cx,
                    )
                });
                *leaf_holder.borrow_mut() = Some(leaf.clone());
                ParentHost {
                    sibling,
                    leaf,
                    bar_style,
                    sibling_style,
                }
            }
        });
        cx.run_until_parked();
        let initial_sibling_renders = sibling_renders.load(Ordering::SeqCst);
        assert!(initial_sibling_renders >= 1);

        // Drain any initial mount RAFs, then push a large CPU/RAM jump and notify ONLY the leaf.
        let _ = window.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();

        let snap2 = TelemetrySnapshot {
            cpu_usage_pct: 78.0,
            mem_used_bytes: 13_000_000_000,
            ..snap1
        };
        assert!(shared.publish_local_for_bench(snap2));

        let leaf_entity = leaf_holder.borrow().clone().expect("leaf entity created");
        cx.update(|cx| cx.notify(leaf_entity.entity_id()));
        cx.run_until_parked();

        // Notifying ONLY the telemetry leaf preserves cached sibling views (unlike `window.refresh()`).
        assert_eq!(
            sibling_renders.load(Ordering::SeqCst),
            initial_sibling_renders,
            "leaf-entity notification must not bust cached sibling views"
        );

        // Static ProgressBar::animated(false) MUST schedule 0 RAF frames even on Ultra policy.
        let rafs = window
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            rafs, 0,
            "telemetry bar ProgressBars must schedule 0 spring RAF frames"
        );
    }
}
