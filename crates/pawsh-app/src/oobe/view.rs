//! Dedicated 4-step GPUI 0.3 Out-of-Box Experience (OOBE) first-run setup window
//! (`880 × 620`, calm custom drag titlebar, single quiet top step indicator, live locale &
//! side-by-side theme preview, directional zero-reflow step transitions, and low-end PC presets).

use crate::i18n::{WorkbenchKey, plugins_meta};
use crate::oobe::i18n::{OobeKey, ensure_oobe_i18n_registered};
use crate::oobe::state::{
    OOBE_ACCENT_SWATCHES, OOBE_AUTO_SYNC_INTERVAL_PRESETS, OOBE_BG_PRESETS, OOBE_CURSOR_PRESETS,
    OOBE_MOTION_PRESETS, OobeAppearanceMode, OobeExitGuard, OobeLaunchConfig, OobePluginCategory,
    OobePluginOption, OobePresetBundle, OobeResult, OobeState, OobeStep, OobeThemeOption,
    dependency_label_msg, oobe_exit_duration, oobe_motion_preset_label_msg,
};
use crate::terminal_pane::font_plan::{font_from_plan, resolve_window_font_plan};
use crate::workspace_hub::AppSharedContext;
#[cfg(test)]
use gpui_kit::WindowHandle;
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, Context, ElementId, Entity, FocusHandle, Focusable, Font,
    FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Pixels, Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Task,
    TitlebarOptions, Window, WindowBackgroundAppearance, WindowControlArea, WindowOptions, canvas,
    div, point, px, rgba, size,
};
use pawsh_config::default_font_fallbacks;
use pawsh_core::{
    BackdropMode, CursorBlinkStyle, I18nSnapshot, Locale, RgbColor, ThemePalette, ThemeTone,
    global_i18n,
};
use pawsh_ui::components::{
    Badge, Button, ButtonVariant, CardRow, Chip, ControlSize, EmptyState, Icon, SectionHeader,
    SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingRow, SettingsGroup, StepItem,
    Stepper, SwatchPill, Switch, ToggleRow, Tone,
};
use pawsh_ui::icons::{ICON_INLINE, ICON_SM, IconName, render_icon};
#[cfg(not(test))]
use pawsh_ui::motion::detect_os_reduce_motion;
use pawsh_ui::motion::{
    EasingCurve, MotionChannel, MotionExt, MotionPolicy, MotionPreset, MotionTokens,
    PageTransitionController, PrepaintMotionElement, PresenceController, SmoothScrollExt,
    SpringPreset, TransitionDirection, TransitionPreset, lerp_f32, lerp_hsla, with_hover_motion,
    with_motion_value,
};
#[cfg(not(test))]
use pawsh_ui::spawn_system_accent_watcher;
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla, swatch_dot_border};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
use pawsh_ui::window_chrome::{
    WindowControls, appearance_tone, handle_titlebar_drag_mouse_down, pawsh_window_options,
    render_client_resize_handles,
};
use pawsh_ui::{
    I18nUiExt, SystemAccentWatcher, UiScale, ViewportScaleMetrics, WhenExt, detect_system_accent,
    ui_rem,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Default width of the dedicated OOBE setup window (logical pixels).
pub const OOBE_WINDOW_WIDTH: f32 = 880.0;

/// Default height of the dedicated OOBE setup window (logical pixels).
pub const OOBE_WINDOW_HEIGHT: f32 = 620.0;

/// Minimum resizable width of the OOBE setup window (logical pixels).
pub const OOBE_MIN_WIDTH: f32 = 720.0;

/// Minimum resizable height of the OOBE setup window (logical pixels).
pub const OOBE_MIN_HEIGHT: f32 = 520.0;

const OOBE_TITLEBAR_HEIGHT: f32 = 40.0;
const OOBE_STEP_SLIDE_PX: f32 = 32.0;
const OOBE_EXIT_LIFT_PX: f32 = 10.0;
const PREVIEW_BLEND_BASE_MS: u64 = 180;

/// Shared map recording laid-out element bounds during headless GPUI layout audits.
pub type OobeBoundsProbeMap = Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>;

#[cfg(test)]
type BoundsProbeMap = OobeBoundsProbeMap;

/// Callback invoked once when the user completes (`Launch Pawsh`) or skips (`Skip`) OOBE.
pub type OobeFinishCallback = Box<dyn FnMut(OobeResult, &mut Window, &mut App)>;

/// Builds verified GPUI 0.3 [`WindowOptions`] for the centered `880 × 620` OOBE setup window.
pub fn oobe_window_options(cx: &App) -> WindowOptions {
    ensure_oobe_i18n_registered();
    let bounds = Bounds::centered(
        None,
        size(px(OOBE_WINDOW_WIDTH), px(OOBE_WINDOW_HEIGHT)),
        cx,
    );
    let mut options = pawsh_window_options(bounds, WindowBackgroundAppearance::Opaque);
    let title = global_i18n().snapshot().msg_shared(OobeKey::WindowTitle);
    options.titlebar = Some(TitlebarOptions {
        title: Some(title),
        appears_transparent: true,
        traffic_light_position: Some(point(px(14.0), px(13.0))),
    });
    options.window_min_size = Some(size(px(OOBE_MIN_WIDTH), px(OOBE_MIN_HEIGHT)));
    options
}

/// Opens the dedicated `880 × 620` OOBE setup window and returns the async open [`Task`].
///
/// Prefer [`open_oobe_window`] for fire-and-forget launching from settings or workbench;
/// use this variant in `main.rs` when startup needs to inspect open failure directly.
pub fn open_oobe_window_async(
    launch: OobeLaunchConfig,
    on_finish: OobeFinishCallback,
    cx: &mut App,
) -> Task<anyhow::Result<(gpui_kit::AnyWindowHandle, Entity<OobeWindowView>)>> {
    ensure_oobe_i18n_registered();
    let options = oobe_window_options(cx);
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        cx.new(|cx| OobeWindowView::new(launch, on_finish, window, cx))
    });
    cx.activate(true);
    cx.spawn(async move |_cx| opening.await)
}

/// Opens the dedicated `880 × 620` OOBE setup window and detaches its open task cleanly.
pub fn open_oobe_window(launch: OobeLaunchConfig, on_finish: OobeFinishCallback, cx: &mut App) {
    let task = open_oobe_window_async(launch, on_finish, cx);
    cx.spawn(async move |_cx| {
        if let Err(err) = task.await {
            tracing::error!(?err, "failed to open Pawsh OOBE setup window");
        }
    })
    .detach();
}

/// Schedules a view re-render at `due`, deduplicating against an already-earlier pending wake
/// so low-end FPS caps throttle smoothly without spawning redundant timers.
fn schedule_oobe_wake(
    slot: &mut Option<(Instant, Task<()>)>,
    due: Instant,
    window: &Window,
    cx: &App,
) {
    let now = cx.background_executor().now();
    if let Some((existing_due, _)) = slot
        && now < *existing_due
        && *existing_due <= due
    {
        return;
    }
    let view = window.current_view();
    let task = window.spawn(cx, async move |cx| {
        loop {
            let delay = due.saturating_duration_since(cx.background_executor().now());
            if delay.is_zero() {
                break;
            }
            cx.background_executor().timer(delay).await;
        }
        let _ = cx.update(move |_, cx| cx.notify(view));
    });
    *slot = Some((due, task));
}

#[derive(Clone, Copy, Debug)]
struct StepRenderCtx {
    interactive: bool,
    allow_stagger: bool,
    epoch: u64,
}

struct SummaryRowSpec {
    id: &'static str,
    probe_key: &'static str,
    icon: IconName,
    label: SharedString,
    value: AnyElement,
    target_step: OobeStep,
    open_appearance_customize: bool,
}

impl StepRenderCtx {
    #[inline]
    const fn stagger_id(self, prefix: &'static str, slot: u64) -> (&'static str, u64) {
        (prefix, (self.epoch << 4) | (slot & 0x0F))
    }
}

/// Smoothly interpolated Step 2 mini-terminal palette colors (`Hsla`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct MiniTerminalColors {
    term_bg: Hsla,
    surface: Hsla,
    border: Hsla,
    term_fg: Hsla,
    text_muted: Hsla,
    accent: Hsla,
    cursor: Hsla,
}

impl MiniTerminalColors {
    fn from_palette(palette: &ThemePalette) -> Self {
        let c = &palette.colors;
        Self {
            term_bg: rgb_to_hsla(c.term_bg, 1.0),
            surface: rgb_to_hsla(c.surface, 1.0),
            border: rgb_to_hsla(c.border, 1.0),
            term_fg: rgb_to_hsla(c.term_fg, 1.0),
            text_muted: rgb_to_hsla(c.text_muted, 1.0),
            accent: rgb_to_hsla(c.accent, 1.0),
            cursor: rgb_to_hsla(c.cursor, 1.0),
        }
    }

    fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self {
            term_bg: lerp_hsla(a.term_bg, b.term_bg, t),
            surface: lerp_hsla(a.surface, b.surface, t),
            border: lerp_hsla(a.border, b.border, t),
            term_fg: lerp_hsla(a.term_fg, b.term_fg, t),
            text_muted: lerp_hsla(a.text_muted, b.text_muted, t),
            accent: lerp_hsla(a.accent, b.accent, t),
            cursor: lerp_hsla(a.cursor, b.cursor, t),
        }
    }
}

/// Retargetable `Hsla` color transition for Step 2's live mini-terminal preview.
///
/// Smoothly morphs background, chrome, text, accent, and cursor colors over `180ms` on
/// `Ultra`/`Balanced`, and snaps instantaneously on `LowEnd`/`Minimal`/`Off`.
struct PreviewPaletteBlend {
    from: MiniTerminalColors,
    to: MiniTerminalColors,
    current: MiniTerminalColors,
    started_at: Option<Instant>,
    duration: Duration,
    wake: Option<(Instant, Task<()>)>,
}

impl PreviewPaletteBlend {
    fn settled(palette: &ThemePalette) -> Self {
        let colors = MiniTerminalColors::from_palette(palette);
        Self {
            from: colors,
            to: colors,
            current: colors,
            started_at: None,
            duration: Duration::ZERO,
            wake: None,
        }
    }

    fn retarget(&mut self, palette: &ThemePalette, policy: &MotionPolicy, now: Instant) {
        let target = MiniTerminalColors::from_palette(palette);
        if target == self.to {
            return;
        }
        self.advance_to(now);
        let dur = policy.scale_duration(Duration::from_millis(PREVIEW_BLEND_BASE_MS));
        if !policy.should_animate_control()
            || policy.oobe_simplified
            || policy.effective_reduced_motion()
            || dur.is_zero()
        {
            self.snap_to(target);
            return;
        }
        self.from = self.current;
        self.to = target;
        self.duration = dur;
        self.started_at = Some(now);
    }

    fn snap_to(&mut self, colors: MiniTerminalColors) {
        self.from = colors;
        self.to = colors;
        self.current = colors;
        self.started_at = None;
        self.wake = None;
    }

    fn advance_to(&mut self, now: Instant) -> MiniTerminalColors {
        let Some(started) = self.started_at else {
            return self.current;
        };
        let elapsed = now.saturating_duration_since(started).as_secs_f32();
        let total = self.duration.as_secs_f32().max(0.001);
        let raw_t = (elapsed / total).clamp(0.0, 1.0);
        let eased = EasingCurve::EaseOutCubic.evaluate(raw_t);
        self.current = MiniTerminalColors::lerp(self.from, self.to, eased);
        if raw_t >= 1.0 {
            self.snap_to(self.to);
        }
        self.current
    }

    fn tick_with_cx(
        &mut self,
        window: &Window,
        cx: &App,
        policy: &MotionPolicy,
    ) -> MiniTerminalColors {
        if !policy.should_animate_control() || policy.oobe_simplified || cx.reduce_motion() {
            if self.started_at.is_some() {
                self.snap_to(self.to);
            }
            return self.current;
        }
        let now = cx.background_executor().now();
        let colors = self.advance_to(now);
        if self.started_at.is_some() {
            if let Some(interval) = policy.frame_interval() {
                schedule_oobe_wake(&mut self.wake, now + interval, window, cx);
            } else {
                window.request_animation_frame();
            }
        }
        colors
    }

    #[cfg(test)]
    fn is_animating(&self) -> bool {
        self.started_at.is_some()
    }
}

/// Active completion/skip exit lift-and-fade state prior to invoking [`OobeFinishCallback`].
struct OobeExitPhase {
    started_at: Instant,
    duration: Duration,
    wake: Option<(Instant, Task<()>)>,
    _handoff_task: Task<()>,
}

/// GPUI 0.3 root view for the 4-step Pawsh OOBE First-Run Setup Window.
pub struct OobeWindowView {
    state: OobeState,
    theme: Arc<ResolvedTheme>,
    motion: MotionPolicy,
    previous_global_motion: Option<MotionPolicy>,
    previous_reduce_motion: bool,
    page_transition: PageTransitionController<OobeStep>,
    back_presence: PresenceController,
    follow_pair_presence: PresenceController,
    preview_blend: PreviewPaletteBlend,
    customize_appearance_open: bool,
    customize_plugins_open: bool,
    exit_guard: OobeExitGuard,
    exit_phase: Option<OobeExitPhase>,
    on_finish: Option<OobeFinishCallback>,
    focus_handle: FocusHandle,
    cursor_phase_start: Instant,
    preview_blink_task: Option<Task<()>>,
    _appearance_sub: Subscription,
    _activation_sub: Subscription,
    _system_accent_task: Task<()>,
    _system_accent_watcher: Option<SystemAccentWatcher>,
    ui_scale_override: Option<UiScale>,
    compact_density: bool,
    bounds_probe: Option<OobeBoundsProbeMap>,
}

impl OobeWindowView {
    /// Creates a new [`OobeWindowView`], syncing live OS appearance, motion policy, and i18n.
    pub fn new(
        mut launch: OobeLaunchConfig,
        on_finish: OobeFinishCallback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        ensure_oobe_i18n_registered();
        launch.system_tone = appearance_tone(window.appearance());
        if launch.system_accent.is_none() {
            launch.system_accent = detect_system_accent();
        }
        if let Some(shared) = cx.try_global::<AppSharedContext>() {
            let cli = &shared.cli_opts;
            launch.apply_cli_motion_overrides(
                cli.no_plugins,
                &cli.enable_plugins,
                &cli.disable_plugins,
                &cli.plugin_flags,
            );
        }

        let previous_global_motion = cx.try_global::<MotionPolicy>().copied();
        let previous_reduce_motion = cx.reduce_motion();

        let state = OobeState::new(launch);
        let theme = state.resolve_preview_theme();
        let motion = state.effective_motion_policy();
        cx.set_global(motion);
        cx.set_reduce_motion(motion.effective_reduced_motion());
        pawsh_ui::sync_gpui_kit_theme(&theme, Some(motion), cx);
        pawsh_ui::sync_root_backdrop_deferred(
            theme.surface_style.backdrop_mode == BackdropMode::Opaque,
            theme.window_bg,
            window,
            cx,
        );

        let page_transition = PageTransitionController::new(state.step);
        let back_presence = PresenceController::new(!state.step.is_first(), &motion)
            .with_spring(SpringPreset::Snappy);
        let follow_pair_presence = PresenceController::new(
            state.appearance_mode == OobeAppearanceMode::FollowSystem,
            &motion,
        )
        .with_spring(SpringPreset::Smooth);
        let preview_blend = PreviewPaletteBlend::settled(&state.preview_palette());

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            let next_tone = appearance_tone(window.appearance());
            let mut theme_changed = false;

            if this.state.system_tone != next_tone {
                this.state.set_system_tone(next_tone);
                theme_changed = true;
            }
            #[cfg(not(test))]
            let motion_changed = {
                let next_accent = detect_system_accent();
                let next_os_reduce = detect_os_reduce_motion();
                if this.state.system_accent != next_accent {
                    this.state.set_system_accent(next_accent);
                    theme_changed = true;
                }
                let changed = this.state.set_os_reduce_motion(next_os_reduce);
                if changed {
                    this.sync_motion(cx);
                }
                changed
            };
            #[cfg(test)]
            let motion_changed = false;

            if theme_changed {
                this.refresh_theme(cx);
            }
            if theme_changed || motion_changed {
                cx.notify();
            }
        });

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                return;
            }
            #[cfg(not(test))]
            {
                let next_accent = detect_system_accent();
                let next_os_reduce = detect_os_reduce_motion();
                let mut theme_changed = false;
                let mut motion_changed = false;

                if this.state.system_accent != next_accent {
                    this.state.set_system_accent(next_accent);
                    theme_changed = true;
                }
                if this.state.set_os_reduce_motion(next_os_reduce) {
                    motion_changed = true;
                }
                if motion_changed {
                    this.sync_motion(cx);
                }
                if theme_changed {
                    this.refresh_theme(cx);
                }
                if theme_changed || motion_changed {
                    cx.notify();
                }
            }
            #[cfg(test)]
            let _ = (this, cx);
        });

        #[cfg(not(test))]
        let (system_accent_watcher, system_accent_task) = {
            let (accent_tx, mut accent_rx) =
                tokio::sync::mpsc::unbounded_channel::<Option<RgbColor>>();
            let watcher = Some(spawn_system_accent_watcher(move |next_accent| {
                let _ = accent_tx.send(next_accent);
            }));
            let task = cx.spawn(async move |this, cx| {
                loop {
                    let next = std::future::poll_fn(|wcx| accent_rx.poll_recv(wcx)).await;
                    let Some(mut latest_accent) = next else {
                        break;
                    };
                    while let Ok(newer) = accent_rx.try_recv() {
                        latest_accent = newer;
                    }
                    let still_alive = this
                        .update(cx, |view, cx| {
                            if view.state.system_accent != latest_accent {
                                view.state.set_system_accent(latest_accent);
                                view.refresh_theme(cx);
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !still_alive {
                        break;
                    }
                }
            });
            (watcher, task)
        };
        #[cfg(test)]
        let (system_accent_watcher, system_accent_task) =
            (None::<SystemAccentWatcher>, cx.spawn(async move |_, _| {}));

        let mut view = Self {
            state,
            theme,
            motion,
            previous_global_motion,
            previous_reduce_motion,
            page_transition,
            back_presence,
            follow_pair_presence,
            preview_blend,
            customize_appearance_open: false,
            customize_plugins_open: false,
            exit_guard: OobeExitGuard::new(),
            exit_phase: None,
            on_finish: Some(on_finish),
            focus_handle,
            cursor_phase_start: Instant::now(),
            preview_blink_task: None,
            _appearance_sub: appearance_sub,
            _activation_sub: activation_sub,
            _system_accent_task: system_accent_task,
            _system_accent_watcher: system_accent_watcher,
            ui_scale_override: None,
            compact_density: false,
            bounds_probe: None,
        };
        view.sync_preview_blink_timer(cx);
        view
    }

    /// Returns a read-only reference to the current wizard state.
    pub const fn state(&self) -> &OobeState {
        &self.state
    }

    /// Returns the active [`MotionPolicy`] currently driving OOBE transitions and controls.
    pub const fn motion_policy(&self) -> MotionPolicy {
        self.motion
    }

    /// Navigates directly to `step` (used by stepper interactions and layout tests).
    pub fn go_to_step(&mut self, step: OobeStep, cx: &mut Context<Self>) {
        self.transition_to_step(step, cx);
    }

    /// Sets the active motion preset live inside the OOBE window.
    #[allow(
        dead_code,
        reason = "OOBE controller helper used by tests and motion integrations"
    )]
    pub fn set_motion_preset(&mut self, preset: MotionPreset, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || !self.state.motion_plugin_enabled {
            return;
        }
        self.state.set_motion_preset(preset);
        self.sync_motion(cx);
        cx.notify();
    }

    /// Cycles the active motion preset (`Balanced -> LowEnd -> Off -> Ultra -> Balanced`).
    #[allow(
        dead_code,
        reason = "OOBE controller helper used by tests and motion integrations"
    )]
    pub fn cycle_motion_preset(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || !self.state.motion_plugin_enabled {
            return;
        }
        self.state.cycle_motion_preset();
        self.sync_motion(cx);
        cx.notify();
    }

    /// Enables every compiled plugin (`FullSuite`).
    #[allow(
        dead_code,
        reason = "OOBE controller helper used by tests and plugin integrations"
    )]
    pub fn enable_all_plugins(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.enable_all_plugins();
        self.sync_motion(cx);
        cx.notify();
    }

    /// Attaches a layout bounds probe map (used by headless GPUI layout audits; zero-cost when unset).
    pub fn attach_bounds_probe(&mut self, probe: OobeBoundsProbeMap) {
        self.bounds_probe = Some(probe);
    }

    /// Applies explicit UI scale & density preferences (used by layout audits and density previews).
    pub fn set_ui_preferences(&mut self, ui_scale: f32, compact: bool, cx: &mut Context<Self>) {
        self.ui_scale_override = Some(UiScale::new(ui_scale));
        self.compact_density = compact;
        self.refresh_theme(cx);
        cx.notify();
    }

    fn probe_layer(&self, key: &'static str) -> Option<AnyElement> {
        if let Some(ref map) = self.bounds_probe {
            let map = Rc::clone(map);
            return Some(
                canvas(
                    move |bounds, _, _| {
                        map.borrow_mut().insert(key, bounds);
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0()
                .into_any_element(),
            );
        }
        None
    }

    fn sync_motion(&mut self, cx: &mut Context<Self>) {
        self.motion = self.state.effective_motion_policy();
        cx.set_global(self.motion);
        cx.set_reduce_motion(self.motion.effective_reduced_motion());
        self.back_presence.sync_policy(&self.motion);
        self.follow_pair_presence.sync_policy(&self.motion);
        if !self.motion.should_animate_page() {
            self.page_transition.snap_to(self.state.step);
        }
        self.sync_preview_blink_timer(cx);
    }

    fn refresh_theme(&mut self, cx: &mut Context<Self>) {
        let base = self.state.resolve_preview_theme();
        self.theme = if self.ui_scale_override.is_some() || self.compact_density {
            let scale = self.ui_scale_override.unwrap_or_default().factor();
            Arc::new(
                (*base)
                    .clone()
                    .with_ui_preferences(scale, self.compact_density),
            )
        } else {
            base
        };
        pawsh_ui::sync_gpui_kit_theme(&self.theme, Some(self.motion), cx);
        let now = cx.background_executor().now();
        self.preview_blend
            .retarget(&self.state.preview_palette(), &self.motion, now);
    }

    fn set_locale(&mut self, locale: Option<Locale>, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.set_locale(locale);
        window.set_window_title(global_i18n().snapshot().msg(OobeKey::WindowTitle).as_str());
        if cx.has_global::<AppSharedContext>() {
            cx.global_mut::<AppSharedContext>().bump_locale_revision();
        }
        cx.notify();
    }

    fn set_appearance_mode(&mut self, mode: OobeAppearanceMode, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.set_appearance_mode(mode);
        let now = cx.background_executor().now();
        self.follow_pair_presence
            .set_open_at(mode == OobeAppearanceMode::FollowSystem, now);
        self.refresh_theme(cx);
        cx.notify();
    }

    fn set_follow_preview_tone(&mut self, tone: ThemeTone, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.set_follow_preview_tone(tone);
        self.refresh_theme(cx);
        cx.notify();
    }

    fn select_theme(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        if self.state.select_theme(theme_id) {
            let now = cx.background_executor().now();
            self.follow_pair_presence.set_open_at(
                self.state.appearance_mode == OobeAppearanceMode::FollowSystem,
                now,
            );
            self.refresh_theme(cx);
            cx.notify();
        }
    }

    fn set_use_system_accent(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.set_use_system_accent(enabled);
        self.refresh_theme(cx);
        cx.notify();
    }

    fn set_accent_override(&mut self, color: Option<RgbColor>, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.set_accent_override(color);
        self.refresh_theme(cx);
        cx.notify();
    }

    fn set_bg_override(&mut self, color: Option<RgbColor>, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.bg_override = color;
        self.refresh_theme(cx);
        cx.notify();
    }

    fn set_cursor_override(&mut self, color: Option<RgbColor>, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.cursor_color_override = color;
        self.refresh_theme(cx);
        cx.notify();
    }

    fn set_cursor_blink_style(&mut self, style: CursorBlinkStyle, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.cursor_blink_style = style;
        self.cursor_phase_start = Instant::now();
        self.sync_preview_blink_timer(cx);
        cx.notify();
    }

    fn toggle_customize_appearance(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.customize_appearance_open = !self.customize_appearance_open;
        cx.notify();
    }

    fn toggle_customize_plugins(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.customize_plugins_open = !self.customize_plugins_open;
        cx.notify();
    }

    pub fn toggle_cloud_sync_auto_sync(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || !self.state.show_cloud_sync_onboarding() {
            return;
        }
        self.state.toggle_cloud_sync_auto_sync();
        cx.notify();
    }

    pub fn set_cloud_sync_debounce_secs(&mut self, secs: u64, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || !self.state.show_cloud_sync_onboarding() {
            return;
        }
        self.state.set_cloud_sync_debounce_secs(secs);
        cx.notify();
    }

    /// Resolves effective Step 2 preview cursor blink style respecting `MotionPolicy`.
    fn effective_preview_blink_style(&self) -> CursorBlinkStyle {
        if self.motion.effective_reduced_motion() {
            return CursorBlinkStyle::Solid;
        }
        match self.state.cursor_blink_style {
            CursorBlinkStyle::SmoothFade | CursorBlinkStyle::Pulse
                if !self.motion.allows_smooth_cursor() =>
            {
                CursorBlinkStyle::StepBlink
            }
            other => other,
        }
    }

    /// Drives the live mini-terminal cursor preview animation while on Step 2.
    ///
    /// Schedules zero background timers on other steps, for [`CursorBlinkStyle::Solid`],
    /// or when reduced motion / `Off` preset is active, and honors low-end FPS caps.
    fn sync_preview_blink_timer(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done()
            || self.state.step != OobeStep::ThemeAndColors
            || cx.reduce_motion()
            || self.motion.effective_reduced_motion()
        {
            self.preview_blink_task = None;
            return;
        }
        let eff_style = self.effective_preview_blink_style();
        let Some(base_interval) = eff_style.tick_interval(CursorBlinkStyle::DEFAULT_PERIOD_MS)
        else {
            self.preview_blink_task = None;
            return;
        };
        let interval = match self.motion.cursor_tick_cap_ms() {
            Some(cap_ms) => base_interval.max(Duration::from_millis(cap_ms)),
            None => base_interval,
        };

        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.exit_guard.is_exiting_or_done()
                            || view.state.step != OobeStep::ThemeAndColors
                            || !view.effective_preview_blink_style().is_blinking()
                            || cx.reduce_motion()
                            || view.motion.effective_reduced_motion()
                        {
                            view.preview_blink_task = None;
                            return false;
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        });
        self.preview_blink_task = Some(task);
    }

    fn apply_preset(&mut self, preset: OobePresetBundle, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.apply_preset(preset);
        self.sync_motion(cx);
        cx.notify();
    }

    fn toggle_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        if self.state.toggle_plugin(plugin_id).is_some() {
            if plugin_id == "pawsh.motion" {
                self.sync_motion(cx);
            }
            cx.notify();
        }
    }

    fn transition_to_step(&mut self, next: OobeStep, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || self.state.step == next {
            return;
        }
        let prev = self.state.step;
        let dir = TransitionDirection::from_indices(prev.index(), next.index());
        let now = cx.background_executor().now();
        self.state.go_to_step(next);
        self.page_transition
            .transition_to(next, dir, &self.motion, now);
        self.back_presence.set_open_at(!next.is_first(), now);
        if next == OobeStep::ThemeAndColors {
            self.cursor_phase_start = Instant::now();
            self.follow_pair_presence
                .set_immediate(self.state.appearance_mode == OobeAppearanceMode::FollowSystem);
            self.preview_blend.snap_to(MiniTerminalColors::from_palette(
                &self.state.preview_palette(),
            ));
        }
        self.sync_preview_blink_timer(cx);
        cx.notify();
    }

    fn go_next_or_finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        if self.state.step.is_last() {
            self.finish(false, window, cx);
        } else if let Some(next) = self.state.step.next() {
            self.transition_to_step(next, cx);
        }
    }

    fn go_prev(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        if let Some(prev) = self.state.step.prev() {
            self.transition_to_step(prev, cx);
        }
    }

    /// Initiates the completion (`skipped = false`) or skip (`skipped = true`) exit handoff.
    ///
    /// Plays a crisp `180ms` lift-and-fade on `Ultra`/`Balanced` before handing off to
    /// `PawshWorkbench`, degrades to `0ms` instant handoff on `LowEnd`/`Minimal`/`Off`, and
    /// strictly prevents double-launch on rapid double-clicks.
    fn finish(&mut self, skipped: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.exit_guard.try_begin(skipped) {
            return;
        }
        self.preview_blink_task = None;

        let exit_dur = if cx.reduce_motion() {
            Duration::ZERO
        } else {
            oobe_exit_duration(&self.motion)
        };
        if exit_dur.is_zero() {
            self.complete_exit(window, cx);
            return;
        }

        let started_at = cx.background_executor().now();
        let window_handle = window.window_handle();
        let weak = cx.weak_entity();
        let handoff_task = cx.spawn(async move |_this, cx| {
            cx.background_executor().timer(exit_dur).await;
            let _ = window_handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| view.complete_exit(window, cx));
            });
        });

        self.exit_phase = Some(OobeExitPhase {
            started_at,
            duration: exit_dur,
            wake: None,
            _handoff_task: handoff_task,
        });
        cx.notify();
    }

    fn complete_exit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(skipped) = self.exit_guard.try_complete() else {
            return;
        };
        self.exit_phase = None;
        let Some(mut cb) = self.on_finish.take() else {
            return;
        };
        if skipped {
            if let Some(prev_policy) = self.previous_global_motion {
                cx.set_global(prev_policy);
            }
            cx.set_reduce_motion(self.previous_reduce_motion);
        }
        let result = self.state.build_result(skipped);
        cb(result, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        let mods = &event.keystroke.modifiers;
        if mods.control || mods.alt || mods.platform {
            return;
        }
        match event.keystroke.key.as_str() {
            "enter" => {
                cx.stop_propagation();
                self.go_next_or_finish(window, cx);
            }
            "escape" => {
                cx.stop_propagation();
                if self.state.step.is_first() {
                    self.finish(true, window, cx);
                } else {
                    self.go_prev(cx);
                }
            }
            _ => {}
        }
    }

    fn wrap_stagger<E: Styled + IntoElement + 'static>(
        &self,
        id: impl Into<ElementId>,
        index: usize,
        dy: f32,
        ctx: StepRenderCtx,
        el: E,
    ) -> AnyElement {
        if ctx.allow_stagger && self.motion.allows_oobe_stagger() {
            el.motion_stagger(id, &self.motion, index, dy)
        } else {
            el.into_any_element()
        }
    }

    fn render_titlebar(&self, i18n: &I18nSnapshot) -> AnyElement {
        let theme = self.theme.as_ref();

        let mut bar = div()
            .id("oobe-titlebar")
            .relative()
            .h(ui_rem(OOBE_TITLEBAR_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .bg(theme.titlebar_bg)
            .border_b_1()
            .border_color(theme.divider_hairline)
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                handle_titlebar_drag_mouse_down(ev, window);
            });

        #[cfg(target_os = "macos")]
        {
            bar = bar.child(
                div()
                    .w(px(MACOS_TRAFFIC_LIGHT_INSET))
                    .h_full()
                    .flex_shrink_0()
                    .window_control_area(WindowControlArea::Drag),
            );
        }

        // Calm brand mark + window title
        bar = bar.child(
            div()
                .h_full()
                .min_w_0()
                .flex_shrink(1.0)
                .overflow_hidden()
                .pl(ui_rem(if cfg!(target_os = "macos") { 6.0 } else { 14.0 }))
                .pr(ui_rem(10.0))
                .flex()
                .items_center()
                .gap(ui_rem(8.0))
                .window_control_area(WindowControlArea::Drag)
                .child(render_icon(IconName::Pawsh, ICON_INLINE, theme.accent))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(ui_rem(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .child("Pawsh"),
                ),
        );

        // Flexible drag spacer
        bar = bar.child(
            div()
                .id("oobe-titlebar-drag-spacer")
                .flex_1()
                .min_w(ui_rem(24.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        );

        // Platform-aware window close control (no-op on macOS, native close glyph on Windows/Linux)
        bar = bar.child(
            WindowControls::new("oobe-win", theme)
                .show_minimize(false)
                .show_maximize(false)
                .show_divider(false)
                .close_tooltip(i18n.msg_shared(WorkbenchKey::TooltipCloseWindow))
                .motion(self.motion),
        );

        if let Some(probe) = self.probe_layer("titlebar") {
            bar = bar.child(probe);
        }

        bar.into_any_element()
    }

    fn render_stepper(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let active_idx = self.state.step.index();
        let is_exiting = self.exit_guard.is_exiting_or_done();

        let steps: Vec<StepItem> = OobeStep::ALL
            .into_iter()
            .enumerate()
            .map(|(idx, step)| {
                StepItem::new(i18n.msg_shared(step.short_label_msg()))
                    .completed(idx < active_idx)
                    .disabled(is_exiting)
            })
            .collect();

        let weak = cx.weak_entity();
        let stepper = Stepper::new(
            "oobe-stepper-track",
            steps,
            active_idx,
            IconName::Check,
            &theme.components,
        )
        .motion(self.motion)
        .on_step_click(move |idx, _, cx| {
            if let Some(step) = OobeStep::ALL.get(idx).copied() {
                let _ = weak.update(cx, |this, cx| this.go_to_step(step, cx));
            }
        });

        div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .px(ui_rem(24.0))
            .py(ui_rem(10.0))
            .bg(theme.window_bg)
            .border_b_1()
            .border_color(theme.divider_hairline)
            .child(div().w_full().max_w(ui_rem(620.0)).mx_auto().child(stepper))
            .when_some(self.probe_layer("stepper"), ParentElement::child)
            .into_any_element()
    }

    fn render_step_heading(&self, step: OobeStep, i18n: &I18nSnapshot) -> AnyElement {
        let theme = self.theme.as_ref();

        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(4.0))
            .child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(20.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .child(i18n.msg_shared(step.title_msg())),
            )
            .into_any_element()
    }

    fn render_disclosure_header(
        &self,
        id: &'static str,
        label: SharedString,
        open: bool,
        interactive: bool,
        on_toggle: impl Fn(&mut Self, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let policy = self.motion;
        let text_color = theme.text;
        let muted = theme.text_muted;
        let hover_bg = theme.components.control_hover;
        let radius_sm = theme.components.radius_sm;
        let rot_target = if open { 90.0 } else { 0.0 };
        let weak = cx.weak_entity();
        let on_toggle = Arc::new(on_toggle);

        with_hover_motion(id, interactive, &policy, move |hover_t| {
            let bg = lerp_hsla(rgba(0x00000000).into(), hover_bg, hover_t);
            let fg = lerp_hsla(muted, text_color, hover_t.max(if open { 0.7 } else { 0.0 }));
            let mut row = div()
                .id(SharedString::from(format!("{id}-btn")))
                .w_full()
                .min_w(ui_rem(0.0))
                .px(ui_rem(6.0))
                .py(ui_rem(7.0))
                .rounded(ui_rem(radius_sm))
                .bg(bg)
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(7.0))
                .child(
                    with_motion_value(
                        SharedString::from(format!("{id}-chevron")),
                        div().flex_shrink_0().flex().items_center().justify_center(),
                        rot_target,
                        &policy,
                        SpringPreset::Snappy,
                        MotionTokens::DEFAULT.fast,
                        move |wrap, deg| {
                            wrap.child(Icon::new(IconName::ChevronRight, 13.0, fg).rotate_deg(deg))
                        },
                    )
                    .channel(MotionChannel::Control),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                );
            if interactive {
                let weak = weak.clone();
                let on_toggle = Arc::clone(&on_toggle);
                row = row.cursor_pointer().on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| on_toggle(this, cx));
                });
            }
            row
        })
        .into_any_element()
    }

    fn render_step_layer(
        &self,
        step: OobeStep,
        ctx: StepRenderCtx,
        preview_colors: MiniTerminalColors,
        i18n: &I18nSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match step {
            OobeStep::ThemeAndColors => {
                self.render_step_theme_and_colors(ctx, preview_colors, i18n, window, cx)
            }
            OobeStep::Language | OobeStep::Plugins | OobeStep::Ready => {
                let max_w = match step {
                    OobeStep::Language => 520.0,
                    OobeStep::Plugins => 720.0,
                    OobeStep::Ready => 560.0,
                    OobeStep::ThemeAndColors => 840.0,
                };
                let body = match step {
                    OobeStep::Language => self.render_step_language(ctx, i18n, cx),
                    OobeStep::Plugins => self.render_step_plugins(ctx, i18n, cx),
                    OobeStep::Ready => self.render_step_ready(ctx, i18n, cx),
                    OobeStep::ThemeAndColors => unreachable!(),
                };
                let scroll_key =
                    (ctx.epoch << 3) | (step.index() as u64) | (u64::from(!ctx.interactive) << 7);
                let inner = div()
                    .w_full()
                    .max_w(ui_rem(max_w))
                    .mx_auto()
                    .px(ui_rem(24.0))
                    .py(ui_rem(24.0))
                    .child(body);
                if ctx.interactive {
                    div()
                        .id(ElementId::from(("oobe-step-scroll", scroll_key)))
                        .size_full()
                        .min_h_0()
                        .overflow_y_scroll()
                        .child(inner)
                        .smooth_scroll()
                        .into_any_element()
                } else {
                    div()
                        .size_full()
                        .min_h_0()
                        .overflow_hidden()
                        .child(inner)
                        .into_any_element()
                }
            }
        }
    }

    fn render_step_language(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let policy = self.motion;
        let detected = Locale::detect_system();
        let follow_title =
            i18n.fmt_shared(OobeKey::lang_follow_system_badge(detected.native_name()));

        let options: [(Option<Locale>, &'static str, SharedString); 3] = [
            (None, "auto", follow_title),
            (
                Some(Locale::En),
                "en",
                i18n.msg_shared(OobeKey::LangEnTitle),
            ),
            (
                Some(Locale::ZhCn),
                "zh",
                i18n.msg_shared(OobeKey::LangZhTitle),
            ),
        ];

        let mut list = div().w_full().flex().flex_col().gap(ui_rem(8.0));

        for (idx, (choice, slug, title)) in options.into_iter().enumerate() {
            let selected = self.state.locale == choice;
            let rest_bg = if selected {
                theme.accent_subtle_bg
            } else {
                theme.components.control_bg
            };
            let hover_bg = if selected {
                theme.components.accent_subtle_hover()
            } else {
                theme.components.control_hover
            };
            let border_color = if selected {
                theme.accent.alpha(0.55)
            } else {
                theme.subtle_border
            };
            let glyph_fg = if selected {
                theme.accent
            } else {
                theme.text_muted
            };
            let probe_key = match slug {
                "auto" => "s1-lang-auto",
                "en" => "s1-lang-en",
                _ => "s1-lang-zh",
            };
            let probe = self.probe_layer(probe_key);
            let title_color = theme.text;
            let accent_color = theme.accent;
            let weak = cx.weak_entity();

            let row = with_hover_motion(
                SharedString::from(format!("oobe-lang-hover-{slug}")),
                ctx.interactive,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rest_bg, hover_bg, hover_t);
                    let mut el = div()
                        .id(SharedString::from(format!("oobe-lang-card-{slug}")))
                        .relative()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .px(ui_rem(16.0))
                        .py(ui_rem(13.0))
                        .rounded(ui_rem(10.0))
                        .bg(bg)
                        .border_1()
                        .border_color(border_color)
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(14.0))
                        .child(
                            div()
                                .w(ui_rem(28.0))
                                .h(ui_rem(28.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(match choice {
                                    None => render_icon(IconName::Globe, 17.0, glyph_fg)
                                        .into_any_element(),
                                    Some(Locale::En) => div()
                                        .text_size(ui_rem(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(glyph_fg)
                                        .child("EN")
                                        .into_any_element(),
                                    Some(Locale::ZhCn) => div()
                                        .text_size(ui_rem(14.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(glyph_fg)
                                        .child("中")
                                        .into_any_element(),
                                }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .flex()
                                .flex_col()
                                .gap(ui_rem(2.0))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(13.5))
                                        .font_weight(if selected {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(title_color)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .w(ui_rem(18.0))
                                .h(ui_rem(18.0))
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(selected, |d| {
                                    d.child(render_icon(IconName::Check, 15.0, accent_color))
                                }),
                        );
                    if let Some(p) = probe {
                        el = el.child(p);
                    }
                    if ctx.interactive {
                        let weak = weak.clone();
                        el = el.cursor_pointer().on_click(move |_, window, cx| {
                            let _ = weak.update(cx, |this, cx| this.set_locale(choice, window, cx));
                        });
                    }
                    el
                },
            );

            list = list.child(self.wrap_stagger(
                ctx.stagger_id("oobe-s1-row", (idx + 1) as u64),
                idx + 1,
                8.0,
                ctx,
                div().w_full().child(row),
            ));
        }

        // Calm centered editorial header (bare emblem, zero glowing box)
        let header = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(ui_rem(10.0))
            .child(render_icon(IconName::Pawsh, 28.0, theme.accent))
            .child(
                div().w_full().flex().flex_col().items_center().child(
                    div()
                        .text_size(ui_rem(22.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(OobeKey::Step1Title)),
                ),
            );

        div()
            .relative()
            .w_full()
            .pt(ui_rem(24.0))
            .flex()
            .flex_col()
            .gap(ui_rem(28.0))
            .when_some(self.probe_layer("s1-column"), ParentElement::child)
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s1-hero", 0), 0, 6.0, ctx, header))
            .child(list)
            .into_any_element()
    }

    fn render_step_theme_and_colors(
        &self,
        ctx: StepRenderCtx,
        preview_colors: MiniTerminalColors,
        i18n: &I18nSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let preview_tone = self.state.preview_tone();

        let vp_metrics = ViewportScaleMetrics::from_window(window);
        let design_w = vp_metrics.design_width();
        let is_narrow = design_w < 790.0;
        let outer_px = if is_narrow { 20.0 } else { 24.0 };
        let col_gap = if is_narrow { 16.0 } else { 22.0 };
        let preview_w = (if is_narrow { 264.0_f32 } else { 324.0_f32 })
            .min(((design_w - outer_px * 2.0 - col_gap) * 0.44).max(180.0));

        // 1. Compact Appearance Mode segmented control
        let mode_items: Vec<SegmentedItem> = OobeAppearanceMode::ALL
            .into_iter()
            .map(|mode| SegmentedItem::new(i18n.msg_shared(mode.label_msg())))
            .collect();
        let active_mode_idx = OobeAppearanceMode::ALL
            .iter()
            .position(|&m| m == self.state.appearance_mode)
            .unwrap_or(0);
        let mut mode_ctrl =
            SegmentedControl::new("oobe-appearance-mode", mode_items, active_mode_idx, ct)
                .compact()
                .pill_style(SegmentedPillStyle::Elevated)
                .size(ControlSize::Sm)
                .motion(policy);
        if ctx.interactive {
            let weak = cx.weak_entity();
            mode_ctrl = mode_ctrl.on_change(move |idx, _, cx| {
                if let Some(&mode) = OobeAppearanceMode::ALL.get(idx) {
                    let _ = weak.update(cx, |this, cx| this.set_appearance_mode(mode, cx));
                }
            });
        }

        let mode_row = div()
            .relative()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(ui_rem(8.0))
            .when_some(self.probe_layer("s2-mode-ctrl"), ParentElement::child)
            .child(mode_ctrl);

        // 2. Quiet inline Follow-System pair switcher (no heavy card wrapper)
        let follow_p = self.follow_pair_presence.clamped_value();
        let follow_pair_strip = if self.follow_pair_presence.is_visible() {
            let dark_name = self
                .state
                .find_theme(&self.state.dark_theme_id)
                .map_or_else(|| self.state.dark_theme_id.clone(), |t| t.name.clone());
            let light_name = self
                .state
                .find_theme(&self.state.light_theme_id)
                .map_or_else(|| self.state.light_theme_id.clone(), |t| t.name.clone());
            let previewing_dark = preview_tone == ThemeTone::Dark;
            let strip_interactive = ctx.interactive && self.follow_pair_presence.target_open();

            let pair_row = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(self.render_pair_preview_pill(
                    "oobe-preview-dark-pair",
                    format!("{}: {}", i18n.msg(OobeKey::ThemePairDarkLabel), dark_name),
                    previewing_dark,
                    ThemeTone::Dark,
                    strip_interactive,
                    cx,
                ))
                .child(self.render_pair_preview_pill(
                    "oobe-preview-light-pair",
                    format!("{}: {}", i18n.msg(OobeKey::ThemePairLightLabel), light_name),
                    !previewing_dark,
                    ThemeTone::Light,
                    strip_interactive,
                    cx,
                ));

            let mut container = div().w_full().overflow_hidden().opacity(follow_p);
            if follow_p < 0.999 {
                container = container.max_h(ui_rem(lerp_f32(0.0, 44.0, follow_p)));
            }
            Some(container.child(pair_row).into_any_element())
        } else {
            None
        };

        // 3. Clean 2-column theme gallery (crisp thumbnails, no noisy per-card badges)
        let visible_themes: Vec<&OobeThemeOption> = self
            .state
            .themes
            .iter()
            .filter(|opt| match self.state.appearance_mode {
                OobeAppearanceMode::FollowSystem => true,
                OobeAppearanceMode::Dark => opt.tone == ThemeTone::Dark,
                OobeAppearanceMode::Light => opt.tone == ThemeTone::Light,
            })
            .collect();

        let mut grid = div().w_full().flex().flex_col().gap(ui_rem(8.0));
        for (row_idx, chunk) in visible_themes.chunks(2).enumerate() {
            let mut row = CardRow::new().gap(8.0);
            for (col_idx, opt) in chunk.iter().enumerate() {
                row = row.child(self.render_theme_card(
                    row_idx * 2 + col_idx,
                    opt,
                    ctx.interactive,
                    cx,
                ));
            }
            if chunk.len() == 1 {
                row = row.child(div().w_full());
            }
            grid = grid.child(row);
        }

        // 4. Collapsible "Customize colors & motion" disclosure
        let cust_header = self.render_disclosure_header(
            "oobe-customize-appearance",
            i18n.msg_shared(OobeKey::ThemeCustomizeSection),
            self.customize_appearance_open,
            ctx.interactive,
            Self::toggle_customize_appearance,
            cx,
        );
        let mut cust_block = div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(8.0))
            .pt(ui_rem(4.0))
            .border_t_1()
            .border_color(theme.divider_hairline)
            .when_some(
                self.probe_layer("s2-customize-toggle"),
                ParentElement::child,
            )
            .child(cust_header);
        if self.customize_appearance_open {
            cust_block = cust_block.child(
                div()
                    .w_full()
                    .child(self.render_color_customization_group(ctx.interactive, i18n, cx))
                    .motion_enter("oobe-cust-enter", &policy, TransitionPreset::Fade),
            );
        }

        let mut left_content = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(12.0))
            .child(self.render_step_heading(OobeStep::ThemeAndColors, i18n))
            .child(mode_row);
        if let Some(strip) = follow_pair_strip {
            left_content = left_content.child(strip);
        }
        left_content = left_content.child(grid).child(cust_block);

        let left_scroll_key = (ctx.epoch << 3)
            | (OobeStep::ThemeAndColors.index() as u64)
            | (u64::from(!ctx.interactive) << 7);
        let left_col = if ctx.interactive {
            div()
                .id(ElementId::from(("oobe-s2-left-scroll", left_scroll_key)))
                .relative()
                .flex_1()
                .min_w(ui_rem(0.0))
                .h_full()
                .overflow_y_scroll()
                .pr(ui_rem(4.0))
                .pb(ui_rem(18.0))
                .when_some(self.probe_layer("s2-left"), ParentElement::child)
                .child(left_content)
                .smooth_scroll()
                .into_any_element()
        } else {
            div()
                .relative()
                .flex_1()
                .min_w(ui_rem(0.0))
                .h_full()
                .overflow_hidden()
                .pr(ui_rem(4.0))
                .when_some(self.probe_layer("s2-left"), ParentElement::child)
                .child(left_content)
                .into_any_element()
        };

        // 5. Sticky always-visible mini Pawsh terminal preview on the right
        let preview_col = div()
            .relative()
            .w(ui_rem(preview_w))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap(ui_rem(8.0))
            .when_some(self.probe_layer("s2-preview"), ParentElement::child)
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child(i18n.msg_shared(OobeKey::ThemeTerminalPreviewTitle)),
            )
            .child(self.render_live_terminal_preview(preview_colors, i18n, window, cx));

        div()
            .w_full()
            .max_w(ui_rem(840.0))
            .mx_auto()
            .h_full()
            .min_h_0()
            .px(ui_rem(outer_px))
            .pt(ui_rem(18.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(ui_rem(col_gap))
            .child(left_col)
            .child(preview_col)
            .into_any_element()
    }

    fn render_pair_preview_pill(
        &self,
        id: &'static str,
        label: String,
        active: bool,
        tone: ThemeTone,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let bg = if active {
            theme.accent_subtle_bg
        } else {
            rgba(0x00000000).into()
        };
        let border = if active {
            theme
                .accent
                .alpha(if ct.high_contrast { 1.0 } else { 0.42 })
        } else {
            theme.subtle_border
        };
        let fg = if active { theme.text } else { theme.text_muted };
        let hover_bg = ct.control_hover;
        let pressed_bg = ct.control_active;
        let hover_fg = ct.text;

        let mut el = div()
            .id(id)
            .max_w(ui_rem(220.0))
            .px(ui_rem(9.0))
            .py(ui_rem(4.0))
            .rounded(ui_rem(6.0))
            .bg(bg)
            .border_1()
            .border_color(border)
            .text_size(ui_rem(11.0))
            .font_weight(if active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_color(fg)
            .whitespace_nowrap()
            .truncate()
            .child(label);

        if interactive {
            let weak = cx.weak_entity();
            el = el
                .cursor_pointer()
                .when(!active, |d| {
                    d.hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                        .active(move |s| s.bg(pressed_bg).text_color(hover_fg))
                })
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_follow_preview_tone(tone, cx));
                });
        }
        el.into_any_element()
    }

    fn render_theme_card(
        &self,
        card_idx: usize,
        opt: &OobeThemeOption,
        interactive: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let policy = self.motion;
        let is_dark_pair = opt.tone == ThemeTone::Dark && self.state.dark_theme_id == opt.id;
        let is_light_pair = opt.tone == ThemeTone::Light && self.state.light_theme_id == opt.id;
        let is_previewed = self.state.preview_theme_id() == opt.id;
        let is_selected = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => is_dark_pair || is_light_pair,
            OobeAppearanceMode::Dark => is_dark_pair,
            OobeAppearanceMode::Light => is_light_pair,
        };

        let c = &opt.palette.colors;
        let a = &opt.palette.ansi;
        let dot_colors = [c.accent, a.red, a.green, a.yellow, a.cyan];
        let dot_ring = if opt.palette.is_light {
            rgb_to_hsla(RgbColor::new(15, 23, 42), 0.12)
        } else {
            rgb_to_hsla(RgbColor::WHITE, 0.14)
        };

        let mut dots = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.0))
            .flex_shrink_0();
        for rgb in dot_colors {
            dots = dots.child(
                div()
                    .w(ui_rem(8.0))
                    .h(ui_rem(8.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(rgb, 1.0))
                    .border_1()
                    .border_color(dot_ring),
            );
        }

        // Crisp miniature color thumbnail
        let thumbnail = div()
            .w_full()
            .h(ui_rem(30.0))
            .rounded(ui_rem(6.0))
            .overflow_hidden()
            .border_1()
            .border_color(rgb_to_hsla(c.border, 0.7))
            .bg(rgb_to_hsla(c.term_bg, 1.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .h(ui_rem(8.0))
                    .bg(rgb_to_hsla(c.surface, 0.9))
                    .border_b_1()
                    .border_color(rgb_to_hsla(c.border, 0.45))
                    .px(ui_rem(6.0))
                    .flex()
                    .items_center()
                    .gap(ui_rem(3.0))
                    .child(
                        div()
                            .w(ui_rem(3.5))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .bg(rgb_to_hsla(a.red, 0.75)),
                    )
                    .child(
                        div()
                            .w(ui_rem(3.5))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .bg(rgb_to_hsla(a.yellow, 0.75)),
                    )
                    .child(
                        div()
                            .w(ui_rem(3.5))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .bg(rgb_to_hsla(a.green, 0.75)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .px(ui_rem(7.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(6.0))
                    .child(dots)
                    .child(
                        div()
                            .w(ui_rem(14.0))
                            .h(ui_rem(3.5))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb_to_hsla(c.accent, 0.95)),
                    ),
            );

        let rest_bg = theme.components.control_bg;
        let hover_bg = theme.components.control_hover;
        let border_color = if is_previewed {
            theme.accent.alpha(0.68)
        } else if is_selected {
            theme.accent.alpha(0.35)
        } else {
            theme.subtle_border
        };
        let text_color = theme.text;
        let accent_color = theme.accent;
        let name = opt.name.clone();
        let target_id = opt.id.clone();
        let probe = if card_idx == 0 {
            self.probe_layer("s2-theme-0")
        } else {
            None
        };
        let weak = cx.weak_entity();

        with_hover_motion(
            ElementId::from(("oobe-theme-hover", card_idx)),
            interactive,
            &policy,
            move |hover_t| {
                let bg = lerp_hsla(rest_bg, hover_bg, hover_t);
                let mut el = div()
                    .id(ElementId::from(("oobe-theme-card", card_idx)))
                    .relative()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .p(ui_rem(8.0))
                    .rounded(ui_rem(9.0))
                    .bg(bg)
                    .border_1()
                    .border_color(border_color)
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .child(thumbnail)
                    .child(
                        div()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(ui_rem(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(11.5))
                                    .font_weight(if is_selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(text_color)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .when(is_selected, |d| {
                                d.child(render_icon(
                                    IconName::Check,
                                    12.0,
                                    if is_previewed {
                                        accent_color
                                    } else {
                                        accent_color.alpha(0.65)
                                    },
                                ))
                            }),
                    );
                if let Some(p) = probe {
                    el = el.child(p);
                }
                if interactive {
                    let target_id = target_id.clone();
                    let weak = weak.clone();
                    el = el.cursor_pointer().on_click(move |_, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.select_theme(&target_id, cx));
                    });
                }
                el
            },
        )
        .into_any_element()
    }

    fn render_color_customization_group(
        &self,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;

        // Accent color swatches
        let mut accent_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        if let Some(sys_rgb) = self.state.system_accent {
            let active = self.state.use_system_accent;
            let label = format!(
                "{} · {}",
                i18n.msg(OobeKey::ThemeAccentSystem),
                sys_rgb.to_hex()
            );
            let mut pill =
                SwatchPill::new("oobe-accent-system", rgb_to_hsla(sys_rgb, 1.0), active, ct)
                    .label(label)
                    .check_icon(IconName::Check)
                    .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_use_system_accent(true, cx));
                });
            }
            accent_row = accent_row.child(pill);
        } else if self.state.use_system_accent {
            let fallback_rgb = self.state.active_base_palette().colors.accent;
            let mut pill = SwatchPill::new(
                "oobe-accent-system",
                rgb_to_hsla(fallback_rgb, 1.0),
                true,
                ct,
            )
            .label(i18n.msg_shared(OobeKey::ThemeAccentSystem))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_use_system_accent(true, cx));
                });
            }
            accent_row = accent_row.child(pill);
        }
        for swatch in OOBE_ACCENT_SWATCHES {
            let active =
                !self.state.use_system_accent && self.state.accent_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.accent);
            let mut pill = SwatchPill::new(
                SharedString::from(format!("oobe-accent-{}", swatch.slug)),
                rgb_to_hsla(dot_rgb, 1.0),
                active,
                ct,
            )
            .label(i18n.tr(swatch.label_key))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                let color = swatch.color;
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_accent_override(color, cx));
                });
            }
            accent_row = accent_row.child(pill);
        }

        // Terminal Background presets
        let mut bg_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for swatch in OOBE_BG_PRESETS {
            let active = self.state.bg_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.term_bg);
            let mut pill = SwatchPill::new(
                SharedString::from(format!("oobe-bg-{}", swatch.slug)),
                rgb_to_hsla(dot_rgb, 1.0),
                active,
                ct,
            )
            .label(i18n.tr(swatch.label_key))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                let color = swatch.color;
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_bg_override(color, cx));
                });
            }
            bg_row = bg_row.child(pill);
        }

        // Cursor tint presets
        let effective_accent = self.state.preview_palette().colors.accent;
        let mut cursor_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for swatch in OOBE_CURSOR_PRESETS {
            let active = self.state.cursor_color_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.cursor);
            let mut pill = SwatchPill::new(
                SharedString::from(format!("oobe-cursor-{}", swatch.slug)),
                rgb_to_hsla(dot_rgb, 1.0),
                active,
                ct,
            )
            .label(i18n.tr(swatch.label_key))
            .check_icon(IconName::Check)
            .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                let color = swatch.color;
                pill = pill.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_cursor_override(color, cx));
                });
            }
            cursor_row = cursor_row.child(pill);
        }
        let match_accent_active = self.state.cursor_color_override == Some(effective_accent)
            && !OOBE_CURSOR_PRESETS
                .iter()
                .any(|s| s.color == Some(effective_accent));
        let mut match_pill = SwatchPill::new(
            "oobe-cursor-match-accent",
            rgb_to_hsla(effective_accent, 1.0),
            match_accent_active,
            ct,
        )
        .label(i18n.msg_shared(OobeKey::ThemeCursorAccent))
        .check_icon(IconName::Check)
        .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            match_pill = match_pill.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let accent = this.state.preview_palette().colors.accent;
                    this.set_cursor_override(Some(accent), cx);
                });
            });
        }
        cursor_row = cursor_row.child(match_pill);

        // Cursor blink style segmented control (compact inside stacked row for narrow safety)
        let blink_items: Vec<SegmentedItem> = CursorBlinkStyle::ALL
            .into_iter()
            .map(|style| {
                let key = match style {
                    CursorBlinkStyle::Solid => OobeKey::ThemeBlinkSolid,
                    CursorBlinkStyle::StepBlink => OobeKey::ThemeBlinkStepBlink,
                    CursorBlinkStyle::SmoothFade => OobeKey::ThemeBlinkSmoothFade,
                    CursorBlinkStyle::Pulse => OobeKey::ThemeBlinkPulse,
                };
                SegmentedItem::new(i18n.msg_shared(key))
            })
            .collect();
        let active_blink_idx = CursorBlinkStyle::ALL
            .iter()
            .position(|&s| s == self.state.cursor_blink_style)
            .unwrap_or(1);
        let mut blink_ctrl =
            SegmentedControl::new("oobe-blink-segmented", blink_items, active_blink_idx, ct)
                .compact()
                .pill_style(SegmentedPillStyle::Elevated)
                .size(ControlSize::Sm)
                .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            blink_ctrl = blink_ctrl.on_change(move |idx, _, cx| {
                if let Some(&style) = CursorBlinkStyle::ALL.get(idx) {
                    let _ = weak.update(cx, |this, cx| this.set_cursor_blink_style(style, cx));
                }
            });
        }

        let mut group = SettingsGroup::new(ct)
            .motion(policy)
            .child(
                SettingRow::new(
                    "oobe-cust-accent",
                    i18n.msg_shared(OobeKey::ThemeAccentLabel),
                    ct,
                )
                .stacked(true)
                .control(accent_row)
                .motion(policy),
            )
            .child(
                SettingRow::new("oobe-cust-bg", i18n.msg_shared(OobeKey::ThemeBgLabel), ct)
                    .stacked(true)
                    .control(bg_row)
                    .motion(policy),
            )
            .child(
                SettingRow::new(
                    "oobe-cust-cursor",
                    i18n.msg_shared(OobeKey::ThemeCursorLabel),
                    ct,
                )
                .stacked(true)
                .control(cursor_row)
                .motion(policy),
            )
            .child(
                SettingRow::new(
                    "oobe-cust-blink",
                    i18n.msg_shared(OobeKey::ThemeBlinkLabel),
                    ct,
                )
                .stacked(true)
                .control(
                    div()
                        .relative()
                        .w_full()
                        .flex()
                        .when_some(self.probe_layer("s2-blink-ctrl"), ParentElement::child)
                        .child(blink_ctrl),
                )
                .motion(policy),
            );

        // Motion & Performance preset (clean text-only options)
        if self.state.motion_plugin_enabled {
            let eff_preset = self.state.effective_motion_preset();
            let motion_items: Vec<SegmentedItem> = OOBE_MOTION_PRESETS
                .into_iter()
                .map(|p| SegmentedItem::new(i18n.msg_shared(oobe_motion_preset_label_msg(p))))
                .collect();
            let active_motion_idx = match eff_preset {
                MotionPreset::Ultra => 0,
                MotionPreset::Balanced => 1,
                MotionPreset::LowEnd | MotionPreset::Minimal => 2,
                MotionPreset::Off => 3,
            };
            let mut motion_ctrl =
                SegmentedControl::new("oobe-motion-segmented", motion_items, active_motion_idx, ct)
                    .compact()
                    .pill_style(SegmentedPillStyle::Elevated)
                    .size(ControlSize::Sm)
                    .motion(policy);
            if interactive {
                let weak = cx.weak_entity();
                motion_ctrl = motion_ctrl.on_change(move |idx, _, cx| {
                    if let Some(&preset) = OOBE_MOTION_PRESETS.get(idx) {
                        let _ = weak.update(cx, |this, cx| this.set_motion_preset(preset, cx));
                    }
                });
            }

            let mut motion_row = SettingRow::new(
                "oobe-cust-motion",
                i18n.msg_shared(OobeKey::MotionSection),
                ct,
            )
            .stacked(true)
            .control(
                div()
                    .relative()
                    .w_full()
                    .flex()
                    .when_some(self.probe_layer("s2-motion-ctrl"), ParentElement::child)
                    .child(motion_ctrl),
            )
            .motion(policy);
            if self.state.is_os_reduced_motion_active() {
                motion_row = motion_row.subtitle(i18n.msg_shared(OobeKey::MotionOsReducedHint));
            }

            group = group.child(motion_row);
        }

        group.into_any_element()
    }

    fn render_live_terminal_preview(
        &self,
        colors: MiniTerminalColors,
        i18n: &I18nSnapshot,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        let preview_palette = self.state.preview_palette();
        let eff_blink = self.effective_preview_blink_style();
        let cursor_opacity = eff_blink.opacity_at(
            self.cursor_phase_start.elapsed().as_secs_f32(),
            CursorBlinkStyle::DEFAULT_PERIOD_MS,
            cx.reduce_motion() || self.motion.effective_reduced_motion(),
        );
        render_mini_terminal_box(
            &preview_palette,
            colors,
            eff_blink,
            cursor_opacity,
            i18n,
            window,
        )
    }

    fn render_step_plugins(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let total = self.state.plugins.len();
        let enabled = self.state.enabled_plugin_count();
        let active_preset = self.state.active_preset();

        if total == 0 {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(16.0))
                .child(self.render_step_heading(OobeStep::Plugins, i18n))
                .child(
                    SettingsGroup::new(ct).motion(policy).child(
                        EmptyState::new(i18n.msg_shared(OobeKey::PluginsCoreOnlyTitle), ct)
                            .description(i18n.msg_shared(OobeKey::PluginsCoreOnlyDesc))
                            .icon(IconName::Terminal)
                            .motion(policy),
                    ),
                )
                .into_any_element();
        }

        // 3 distinct profile cards in a CardRow (Recommended / Minimal / Full Suite)
        let profile_order = [
            (
                OobePresetBundle::Recommended,
                IconName::Wand2,
                OobeKey::PluginsPresetRecommendedDesc,
            ),
            (
                OobePresetBundle::Minimal,
                IconName::Terminal,
                OobeKey::PluginsPresetMinimalDesc,
            ),
            (
                OobePresetBundle::FullSuite,
                IconName::Blocks,
                OobeKey::PluginsPresetFullSuiteDesc,
            ),
        ];

        let mut profiles_row = CardRow::new().gap(10.0);
        for (idx, (preset, icon, desc_key)) in profile_order.into_iter().enumerate() {
            let is_active = active_preset == Some(preset);
            let preset_count = self
                .state
                .plugins
                .iter()
                .filter(|p| preset.enables_plugin(p))
                .count();
            let count_text = format!("{preset_count} / {total}");
            let rest_bg = if is_active {
                theme.accent_subtle_bg
            } else {
                theme.components.control_bg
            };
            let hover_bg = if is_active {
                theme.components.accent_subtle_hover()
            } else {
                theme.components.control_hover
            };
            let border_color = if is_active {
                theme.accent.alpha(0.58)
            } else {
                theme.subtle_border
            };
            let icon_color = if is_active {
                theme.accent
            } else {
                theme.text_muted
            };
            let title_color = theme.text;
            let muted_color = theme.text_muted;
            let title = i18n.msg_shared(preset.label_msg());
            let desc = i18n.msg_shared(desc_key);
            let probe_key = match idx {
                0 => "s3-profile-0",
                1 => "s3-profile-1",
                _ => "s3-profile-2",
            };
            let probe = self.probe_layer(probe_key);
            let weak = cx.weak_entity();

            let card = with_hover_motion(
                SharedString::from(format!("oobe-profile-hover-{preset:?}")),
                ctx.interactive,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(rest_bg, hover_bg, hover_t);
                    let mut el = div()
                        .id(SharedString::from(format!("oobe-preset-{preset:?}")))
                        .relative()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .h_full()
                        .p(ui_rem(14.0))
                        .rounded(ui_rem(10.0))
                        .bg(bg)
                        .border_1()
                        .border_color(border_color)
                        .flex()
                        .flex_col()
                        .gap(ui_rem(10.0))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .flex_row()
                                .items_center()
                                .justify_between()
                                .gap(ui_rem(8.0))
                                .child(render_icon(icon, ICON_INLINE, icon_color))
                                .child(
                                    div()
                                        .w(ui_rem(16.0))
                                        .h(ui_rem(16.0))
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(is_active, |d| {
                                            d.child(render_icon(IconName::Check, 14.0, icon_color))
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .flex()
                                .flex_col()
                                .gap(ui_rem(3.0))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(title_color)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(title.clone()),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w(ui_rem(0.0))
                                        .text_size(ui_rem(11.5))
                                        .text_color(muted_color)
                                        .child(desc.clone()),
                                ),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if is_active { icon_color } else { muted_color })
                                .child(count_text.clone()),
                        );
                    if let Some(p) = probe {
                        el = el.child(p);
                    }
                    if ctx.interactive {
                        let weak = weak.clone();
                        el = el.cursor_pointer().on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| this.apply_preset(preset, cx));
                        });
                    }
                    div()
                        .w_full()
                        .h_full()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .flex_row()
                        .items_stretch()
                        .child(el)
                },
            );

            profiles_row = profiles_row.child(self.wrap_stagger(
                ctx.stagger_id("oobe-s3-prof", idx as u64),
                idx,
                8.0,
                ctx,
                div().w_full().h_full().min_w(ui_rem(0.0)).child(card),
            ));
        }

        // Collapsible "Customize individual plugins (N / M)" grouped by category
        let disclosure_label =
            i18n.fmt_shared(OobeKey::plugins_customize_disclosure(enabled, total));
        let disclosure_header = self.render_disclosure_header(
            "oobe-customize-plugins",
            disclosure_label,
            self.customize_plugins_open,
            ctx.interactive,
            Self::toggle_customize_plugins,
            cx,
        );

        let mut customize_section = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(10.0))
            .pt(ui_rem(4.0))
            .border_t_1()
            .border_color(theme.divider_hairline)
            .child(disclosure_header);

        if self.customize_plugins_open {
            let mut categories_col = div().w_full().flex().flex_col().gap(ui_rem(14.0));
            let mut first_row_probed = false;
            for category in OobePluginCategory::ALL {
                let items: Vec<(usize, &OobePluginOption)> = self
                    .state
                    .plugins
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.category == category)
                    .collect();
                if items.is_empty() {
                    continue;
                }
                let (cat_enabled, cat_total) = self.state.category_counts(category);
                let cat_count = i18n.fmt_shared(OobeKey::plugins_cat_count(cat_enabled, cat_total));

                let mut group = SettingsGroup::new(ct).motion(policy);
                for (idx, plugin) in items {
                    let attach_probe = !first_row_probed;
                    first_row_probed = true;
                    group = group.child(self.render_plugin_row(
                        idx,
                        plugin,
                        ctx.interactive,
                        attach_probe,
                        i18n,
                        cx,
                    ));
                }

                categories_col = categories_col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(ui_rem(6.0))
                        .child(
                            SectionHeader::new(i18n.msg_shared(category.label_msg()), ct)
                                .icon(category.icon())
                                .trailing(cat_count),
                        )
                        .child(group),
                );
            }
            customize_section = customize_section.child(categories_col.motion_enter(
                "oobe-plugins-enter",
                &policy,
                TransitionPreset::Fade,
            ));
        }

        let mut step_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(18.0))
            .child(self.render_step_heading(OobeStep::Plugins, i18n))
            .child(
                div()
                    .relative()
                    .w_full()
                    .when_some(self.probe_layer("s3-profiles"), ParentElement::child)
                    .child(profiles_row),
            );

        if self.state.show_cloud_sync_onboarding() {
            step_col =
                step_col.child(self.render_cloud_sync_onboarding_card(ctx.interactive, i18n, cx));
        }

        step_col.child(customize_section).into_any_element()
    }

    fn format_oobe_debounce_interval(secs: u64, i18n: &I18nSnapshot) -> SharedString {
        if secs >= 60 && secs.is_multiple_of(60) {
            i18n.fmt_shared(OobeKey::cloud_sync_interval_mins(secs / 60))
        } else {
            i18n.fmt_shared(OobeKey::cloud_sync_interval_secs(secs))
        }
    }

    fn render_cloud_sync_onboarding_card(
        &self,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let auto_on = self.state.cloud_sync_auto_sync;
        let debounce_secs = self.state.cloud_sync_debounce_secs;

        let mut toggle_row = ToggleRow::new(
            "oobe-cloud-sync-auto-toggle",
            i18n.msg_shared(OobeKey::CloudSyncAutoToggleTitle),
            auto_on,
            ct,
        )
        .subtitle(i18n.msg_shared(OobeKey::CloudSyncAutoToggleDesc))
        .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            toggle_row = toggle_row.on_toggle(move |_, cx| {
                let _ = weak.update(cx, Self::toggle_cloud_sync_auto_sync);
            });
        }

        let mut group = SettingsGroup::new(ct).motion(policy).child(toggle_row);

        if auto_on {
            let mut chips = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(ui_rem(6.0));
            for (idx, preset_secs) in OOBE_AUTO_SYNC_INTERVAL_PRESETS.into_iter().enumerate() {
                let label = Self::format_oobe_debounce_interval(preset_secs, i18n);
                let mut chip = Chip::new(
                    SharedString::from(format!("oobe-cloud-sync-interval-{idx}")),
                    label,
                    ct,
                )
                .active(debounce_secs == preset_secs)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(policy);
                if interactive {
                    let weak = cx.weak_entity();
                    chip = chip.on_click(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.set_cloud_sync_debounce_secs(preset_secs, cx);
                        });
                    });
                }
                chips = chips.child(chip);
            }
            group = group.child(
                SettingRow::new(
                    "oobe-cloud-sync-interval-row",
                    i18n.msg_shared(OobeKey::CloudSyncIntervalLabel),
                    ct,
                )
                .stacked(true)
                .control(chips)
                .motion(policy),
            );
        }

        div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .when_some(self.probe_layer("s3-cloud-sync-card"), ParentElement::child)
            .child(
                SectionHeader::new(i18n.msg_shared(OobeKey::CloudSyncSectionTitle), ct)
                    .icon(IconName::CloudSync),
            )
            .child(group)
            .into_any_element()
    }

    fn render_plugin_row(
        &self,
        idx: usize,
        plugin: &OobePluginOption,
        interactive: bool,
        attach_probe: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let enabled = self.state.is_plugin_enabled(&plugin.id);

        // Warning ONLY when an enabled plugin is missing a required dependency
        let missing_deps: Vec<SharedString> = if enabled {
            plugin
                .dependencies
                .iter()
                .filter(|dep_id| !self.state.is_plugin_enabled(dep_id))
                .map(|dep_id| {
                    let dep_name = i18n.msg(dependency_label_msg(dep_id));
                    i18n.fmt_shared(OobeKey::plugins_badge_requires(dep_name.as_str()))
                })
                .collect()
        } else {
            Vec::new()
        };

        let meta_entry = plugins_meta::plugin_meta(&plugin.id);
        let plugin_name = meta_entry
            .filter(|entry| entry.oobe_name_key == plugin.name_key)
            .map_or_else(
                || i18n.tr_dyn(&plugin.name_key),
                |entry| SharedString::new_static(entry.name(i18n.locale())),
            );
        let plugin_desc = meta_entry
            .filter(|entry| entry.oobe_desc_key == plugin.desc_key)
            .map_or_else(
                || i18n.tr_dyn(&plugin.desc_key),
                |entry| SharedString::new_static(entry.desc(i18n.locale())),
            );

        let mut title_line = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .child(plugin_name),
            );

        for warn in missing_deps {
            title_line = title_line.child(Badge::new(warn, ct).tone(Tone::Warning));
        }

        let toggle = Switch::new(("oobe-plugin-sw", idx), enabled, ct)
            .size(ControlSize::Sm)
            .passive()
            .motion(policy);

        let mut row = div()
            .id(ElementId::from(("oobe-plugin-card", idx)))
            .relative()
            .w_full()
            .min_w(ui_rem(0.0))
            .px(ui_rem(12.0))
            .py(ui_rem(9.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(14.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(10.0))
                    .child(render_icon(
                        plugin.icon(),
                        ICON_SM,
                        if enabled {
                            theme.accent
                        } else {
                            theme.text_muted
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .flex_col()
                            .gap(ui_rem(2.0))
                            .child(title_line)
                            .child(
                                div()
                                    .w_full()
                                    .min_w(ui_rem(0.0))
                                    .text_size(ui_rem(11.0))
                                    .text_color(theme.text_muted)
                                    .child(plugin_desc),
                            ),
                    ),
            )
            .child(div().flex_shrink_0().child(toggle));

        if attach_probe && let Some(probe) = self.probe_layer("s3-plugin-row-0") {
            row = row.child(probe);
        }

        if interactive {
            let plugin_id = plugin.id.clone();
            let weak = cx.weak_entity();
            row = row
                .cursor_pointer()
                .hover(|s| s.bg(ct.control_hover))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| this.toggle_plugin(&plugin_id, cx));
                });
        }

        row.into_any_element()
    }

    fn render_summary_row(
        &self,
        spec: SummaryRowSpec,
        interactive: bool,
        change_label: SharedString,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let SummaryRowSpec {
            id,
            probe_key,
            icon,
            label,
            value,
            target_step,
            open_appearance_customize,
        } = spec;

        let mut btn = Button::new(SharedString::from(format!("{id}-btn")), change_label, ct)
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(policy);
        if interactive {
            let weak = cx.weak_entity();
            btn = btn.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| {
                    if open_appearance_customize {
                        this.customize_appearance_open = true;
                    }
                    this.go_to_step(target_step, cx);
                });
            });
        }

        div()
            .id(id)
            .relative()
            .w_full()
            .min_w(ui_rem(0.0))
            .px(ui_rem(14.0))
            .py(ui_rem(12.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(14.0))
            .when_some(self.probe_layer(probe_key), ParentElement::child)
            .child(
                div()
                    .w(ui_rem(116.0))
                    .flex_shrink_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(8.0))
                    .child(render_icon(icon, ICON_SM, theme.text_muted))
                    .child(
                        div()
                            .min_w(ui_rem(0.0))
                            .text_size(ui_rem(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .whitespace_nowrap()
                            .truncate()
                            .child(label),
                    ),
            )
            .child(div().flex_1().min_w(ui_rem(0.0)).child(value))
            .child(div().flex_shrink_0().child(btn))
            .into_any_element()
    }

    fn render_step_ready(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let change_label = i18n.msg_shared(OobeKey::ActionEdit);

        // Language value
        let resolved_locale = self.state.resolved_locale();
        let lang_value = if self.state.locale.is_none() {
            i18n.fmt_shared(OobeKey::summary_language_follow(
                resolved_locale.native_name(),
            ))
        } else {
            SharedString::new_static(resolved_locale.native_name())
        };

        // Appearance value + tiny 5-dot swatch
        let dark_name = self
            .state
            .find_theme(&self.state.dark_theme_id)
            .map_or_else(|| self.state.dark_theme_id.clone(), |t| t.name.clone());
        let light_name = self
            .state
            .find_theme(&self.state.light_theme_id)
            .map_or_else(|| self.state.light_theme_id.clone(), |t| t.name.clone());
        let theme_text = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => {
                i18n.fmt_shared(OobeKey::summary_theme_follow_pair(&dark_name, &light_name))
            }
            OobeAppearanceMode::Dark => {
                let mode = i18n.msg(OobeKey::ThemeModeDark);
                i18n.fmt_shared(OobeKey::summary_theme_fixed(mode.as_str(), &dark_name))
            }
            OobeAppearanceMode::Light => {
                let mode = i18n.msg(OobeKey::ThemeModeLight);
                i18n.fmt_shared(OobeKey::summary_theme_fixed(mode.as_str(), &light_name))
            }
        };
        let preview = self.state.preview_palette();
        let mut swatch_dots = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.0))
            .flex_shrink_0();
        for rgb in [
            preview.colors.accent,
            preview.ansi.red,
            preview.ansi.green,
            preview.ansi.yellow,
            preview.ansi.cyan,
        ] {
            swatch_dots = swatch_dots.child(
                div()
                    .w(ui_rem(8.0))
                    .h(ui_rem(8.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(rgb, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(rgb, theme)),
            );
        }
        let appearance_val = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .truncate()
                    .child(theme_text),
            )
            .child(swatch_dots)
            .into_any_element();

        // Features value ("preset · N of M enabled")
        let total = self.state.plugins.len();
        let enabled = self.state.enabled_plugin_count();
        let features_text = if total == 0 || enabled == 0 {
            i18n.msg_shared(OobeKey::SummaryPluginsNone)
        } else {
            let preset_msg = self
                .state
                .active_preset()
                .map_or(OobeKey::PluginsPresetCustom, OobePresetBundle::label_msg);
            let preset_name = i18n.msg(preset_msg);
            i18n.fmt_shared(OobeKey::summary_plugins_value(
                preset_name.as_str(),
                enabled,
                total,
            ))
        };

        let mut summary_group = SettingsGroup::new(ct)
            .motion(policy)
            .child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-lang",
                        probe_key: "s4-row-lang",
                        icon: IconName::Globe,
                        label: i18n.msg_shared(OobeKey::SummaryLanguageTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(lang_value)
                            .into_any_element(),
                        target_step: OobeStep::Language,
                        open_appearance_customize: false,
                    },
                    ctx.interactive,
                    change_label.clone(),
                    cx,
                ),
            )
            .child(self.render_summary_row(
                SummaryRowSpec {
                    id: "oobe-summary-edit-theme",
                    probe_key: "s4-row-theme",
                    icon: IconName::Palette,
                    label: i18n.msg_shared(OobeKey::SummaryThemeTitle),
                    value: appearance_val,
                    target_step: OobeStep::ThemeAndColors,
                    open_appearance_customize: false,
                },
                ctx.interactive,
                change_label.clone(),
                cx,
            ))
            .child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-plugins",
                        probe_key: "s4-row-features",
                        icon: IconName::Puzzle,
                        label: i18n.msg_shared(OobeKey::SummaryPluginsTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(features_text)
                            .into_any_element(),
                        target_step: OobeStep::Plugins,
                        open_appearance_customize: false,
                    },
                    ctx.interactive,
                    change_label.clone(),
                    cx,
                ),
            );

        if self.state.motion_plugin_enabled {
            let preset_name = i18n.msg_shared(oobe_motion_preset_label_msg(
                self.state.effective_motion_preset(),
            ));
            summary_group = summary_group.child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-motion",
                        probe_key: "s4-row-motion",
                        icon: IconName::Spline,
                        label: i18n.msg_shared(OobeKey::SummaryMotionTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(preset_name)
                            .into_any_element(),
                        target_step: OobeStep::ThemeAndColors,
                        open_appearance_customize: true,
                    },
                    ctx.interactive,
                    change_label.clone(),
                    cx,
                ),
            );
        }

        if self.state.show_cloud_sync_onboarding() {
            let cs_value = if self.state.cloud_sync_auto_sync {
                let interval =
                    Self::format_oobe_debounce_interval(self.state.cloud_sync_debounce_secs, i18n);
                i18n.fmt_shared(OobeKey::summary_cloud_sync_on(interval.as_ref()))
            } else {
                i18n.msg_shared(OobeKey::SummaryCloudSyncOff)
            };
            summary_group = summary_group.child(
                self.render_summary_row(
                    SummaryRowSpec {
                        id: "oobe-summary-edit-cloud-sync",
                        probe_key: "s4-row-cloud-sync",
                        icon: IconName::CloudSync,
                        label: i18n.msg_shared(OobeKey::SummaryCloudSyncTitle),
                        value: div()
                            .text_size(ui_rem(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .whitespace_nowrap()
                            .truncate()
                            .child(cs_value)
                            .into_any_element(),
                        target_step: OobeStep::Plugins,
                        open_appearance_customize: false,
                    },
                    ctx.interactive,
                    change_label,
                    cx,
                ),
            );
        }

        let header = div().w_full().flex().flex_col().gap(ui_rem(4.0)).child(
            div()
                .text_size(ui_rem(22.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text)
                .child(i18n.msg_shared(OobeKey::Step4Title)),
        );

        div()
            .relative()
            .w_full()
            .pt(ui_rem(28.0))
            .flex()
            .flex_col()
            .gap(ui_rem(20.0))
            .when_some(self.probe_layer("s4-column"), ParentElement::child)
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s4-head", 0), 0, 6.0, ctx, header))
            .child(
                self.wrap_stagger(
                    ctx.stagger_id("oobe-s4-group", 1),
                    1,
                    8.0,
                    ctx,
                    div()
                        .relative()
                        .w_full()
                        .when_some(self.probe_layer("s4-summary-group"), ParentElement::child)
                        .child(summary_group),
                ),
            )
            .into_any_element()
    }

    fn render_footer(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let is_last = self.state.step.is_last();
        let is_exiting = self.exit_guard.is_exiting_or_done();

        // Left: Back button (animated presence)
        let back_p = self.back_presence.clamped_value();
        let mut left_slot = div().flex().items_center().justify_start();
        if self.back_presence.is_visible() {
            let back_interactive = !is_exiting && self.back_presence.target_open();
            let weak_back = cx.weak_entity();
            let mut back_btn =
                Button::new("oobe-footer-back", i18n.msg_shared(OobeKey::ActionBack), ct)
                    .variant(ButtonVariant::Secondary)
                    .size(ControlSize::Md)
                    .disabled(!back_interactive)
                    .motion(policy);
            if back_interactive {
                back_btn = back_btn.on_click(move |_, cx| {
                    let _ = weak_back.update(cx, OobeWindowView::go_prev);
                });
            }
            let dx = if policy.should_animate_oobe_slide() {
                (1.0 - back_p) * -8.0
            } else {
                0.0
            };
            left_slot = left_slot.child(PrepaintMotionElement::new(
                div().opacity(back_p).child(back_btn),
                point(px(dx), px(0.0)),
                false,
            ));
        }

        // Right: Quiet Skip (steps 1-3) + crisp Continue / Launch Pawsh (no halo shadow)
        let primary_label = if is_last {
            i18n.msg_shared(OobeKey::ActionLaunch)
        } else {
            i18n.msg_shared(OobeKey::ActionNext)
        };

        let weak_primary = cx.weak_entity();
        let mut primary_btn = Button::new("oobe-footer-primary", primary_label, ct)
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Md)
            .disabled(is_exiting)
            .motion(policy)
            .on_click(move |window, cx| {
                let _ = weak_primary.update(cx, |this, cx| this.go_next_or_finish(window, cx));
            });
        if !is_last {
            primary_btn = primary_btn.trailing_icon(IconName::ChevronRight);
        }

        let mut right_slot = div()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(ui_rem(8.0));

        if !is_last {
            let weak_skip = cx.weak_entity();
            let skip_btn =
                Button::new("oobe-footer-skip", i18n.msg_shared(OobeKey::ActionSkip), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Md)
                    .disabled(is_exiting)
                    .motion(policy)
                    .on_click(move |window, cx| {
                        let _ = weak_skip.update(cx, |this, cx| this.finish(true, window, cx));
                    });
            right_slot = right_slot.child(skip_btn);
        }

        right_slot = right_slot.child(primary_btn);

        div()
            .relative()
            .w_full()
            .h(ui_rem(56.0))
            .flex_shrink_0()
            .px(ui_rem(24.0))
            .bg(theme.window_bg)
            .border_t_1()
            .border_color(theme.divider_hairline)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(ui_rem(12.0))
            .when_some(self.probe_layer("footer"), ParentElement::child)
            .child(left_slot)
            .child(right_slot)
            .into_any_element()
    }
}

impl Focusable for OobeWindowView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for OobeWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui_scale = self.ui_scale_override.unwrap_or_else(|| {
            cx.try_global::<AppSharedContext>()
                .map_or_else(UiScale::default, AppSharedContext::ui_scale)
        });
        ui_scale.apply_to_window(window);
        let policy = self.motion;
        let i18n = global_i18n().snapshot();

        // Advance stateful motion controllers deterministically with FPS-cap awareness.
        self.page_transition.tick_with_cx(window, cx, &policy);
        self.back_presence.tick_with_cx(window, cx, &policy, false);
        self.follow_pair_presence
            .tick_with_cx(window, cx, &policy, false);
        let preview_colors = self.preview_blend.tick_with_cx(window, cx, &policy);

        // Advance completion/skip exit lift-and-fade phase when active.
        let (exit_opacity, exit_dy) = if let Some(exit) = self.exit_phase.as_mut() {
            let now = cx.background_executor().now();
            let elapsed = now.saturating_duration_since(exit.started_at).as_secs_f32();
            let total = exit.duration.as_secs_f32().max(0.001);
            let raw_t = (elapsed / total).clamp(0.0, 1.0);
            let eased = EasingCurve::EaseInCubic.evaluate(raw_t);
            if raw_t < 1.0 {
                if let Some(interval) = policy.frame_interval() {
                    schedule_oobe_wake(&mut exit.wake, now + interval, window, cx);
                } else {
                    window.request_animation_frame();
                }
            }
            ((1.0 - eased).clamp(0.0, 1.0), -OOBE_EXIT_LIFT_PX * eased)
        } else {
            (1.0, 0.0)
        };

        let titlebar = self.render_titlebar(&i18n);
        let stepper = self.render_stepper(&i18n, cx);
        let footer = self.render_footer(&i18n, cx);

        let epoch = self.page_transition.epoch();
        let slide_base = if policy.should_animate_oobe_slide() {
            OOBE_STEP_SLIDE_PX
        } else {
            0.0
        };
        let in_dx = self.page_transition.incoming_offset(slide_base, &policy);
        let in_alpha = self.page_transition.incoming_opacity();

        let mut step_stage = div()
            .id("oobe-step-stage")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden();

        // Outgoing step layer: non-interactive, clipped, zero-reflow slide + faster clear fade.
        if let Some(&out_step) = self.page_transition.outgoing() {
            let out_dx = self.page_transition.outgoing_offset(slide_base, &policy);
            let out_alpha = self.page_transition.outgoing_opacity();
            let out_ctx = StepRenderCtx {
                interactive: false,
                allow_stagger: false,
                epoch,
            };
            let out_content =
                self.render_step_layer(out_step, out_ctx, preview_colors, &i18n, window, cx);
            let out_layer = div()
                .id(("oobe-step-outgoing", out_step.index()))
                .absolute()
                .inset_0()
                .overflow_hidden()
                .opacity(out_alpha)
                .child(out_content);
            step_stage = step_stage.child(PrepaintMotionElement::new(
                out_layer,
                point(px(out_dx), px(0.0)),
                true,
            ));
        }

        // Active (incoming) step layer
        let in_ctx = StepRenderCtx {
            interactive: !self.exit_guard.is_exiting_or_done(),
            allow_stagger: true,
            epoch,
        };
        let in_layer = div()
            .size_full()
            .min_h_0()
            .opacity(in_alpha)
            .child(self.render_step_layer(
                self.state.step,
                in_ctx,
                preview_colors,
                &i18n,
                window,
                cx,
            ));

        step_stage = step_stage.child(PrepaintMotionElement::new(
            in_layer,
            point(px(in_dx), px(0.0)),
            true,
        ));

        let body_shell = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .opacity(exit_opacity)
            .child(stepper)
            .child(step_stage)
            .child(footer);

        div()
            .id("pawsh-oobe-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(self.theme.window_bg)
            .text_color(self.theme.text)
            .when_some(
                pawsh_ui::resolve_ui_font(window.text_system()),
                Styled::font,
            )
            .on_key_down(cx.listener(Self::on_key_down))
            .child(titlebar)
            .child(PrepaintMotionElement::new(
                body_shell,
                point(px(0.0), px(exit_dy)),
                false,
            ))
            .children(render_client_resize_handles(window))
    }
}

fn preview_mono_font(window: &Window) -> Font {
    let chain = default_font_fallbacks();
    let plan = resolve_window_font_plan(&chain, window.text_system());
    font_from_plan(&plan, false, false)
}

fn render_mini_terminal_box(
    palette: &ThemePalette,
    colors: MiniTerminalColors,
    _blink_style: CursorBlinkStyle,
    cursor_opacity: f32,
    i18n: &I18nSnapshot,
    window: &Window,
) -> AnyElement {
    let a = &palette.ansi;
    let mono = preview_mono_font(window);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .rounded(ui_rem(10.0))
                .overflow_hidden()
                .border_1()
                .border_color(colors.border.alpha(0.75))
                .bg(colors.term_bg)
                .flex()
                .flex_col()
                // Mini terminal chrome bar
                .child(
                    div()
                        .w_full()
                        .h(ui_rem(28.0))
                        .px(ui_rem(10.0))
                        .bg(colors.surface)
                        .border_b_1()
                        .border_color(colors.border.alpha(0.5))
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(8.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(7.0))
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(ui_rem(4.5))
                                        .flex_shrink_0()
                                        .child(
                                            div()
                                                .w(ui_rem(7.5))
                                                .h(ui_rem(7.5))
                                                .rounded_full()
                                                .bg(rgb_to_hsla(a.red, 0.85)),
                                        )
                                        .child(
                                            div()
                                                .w(ui_rem(7.5))
                                                .h(ui_rem(7.5))
                                                .rounded_full()
                                                .bg(rgb_to_hsla(a.yellow, 0.85)),
                                        )
                                        .child(
                                            div()
                                                .w(ui_rem(7.5))
                                                .h(ui_rem(7.5))
                                                .rounded_full()
                                                .bg(rgb_to_hsla(a.green, 0.85)),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(ui_rem(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(colors.text_muted)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(i18n.msg_shared(OobeKey::ThemeTerminalPreviewTab)),
                                ),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(ui_rem(10.0))
                                .text_color(colors.text_muted)
                                .whitespace_nowrap()
                                .child(palette.name.clone()),
                        ),
                )
                // Realistic calm shell preview lines
                .child(
                    div()
                        .w_full()
                        .px(ui_rem(12.0))
                        .py(ui_rem(12.0))
                        .font(mono)
                        .text_size(ui_rem(11.5))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(5.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .text_color(colors.accent)
                                        .font_weight(FontWeight::BOLD)
                                        .whitespace_nowrap()
                                        .child("❯"),
                                )
                                .child(
                                    div()
                                        .text_color(rgb_to_hsla(a.cyan, 1.0))
                                        .whitespace_nowrap()
                                        .child("~/pawsh"),
                                )
                                .child(
                                    div()
                                        .text_color(rgb_to_hsla(a.magenta, 1.0))
                                        .whitespace_nowrap()
                                        .child("main"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(colors.term_fg)
                                        .truncate()
                                        .child("git status -sb"),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .text_color(colors.text_muted)
                                .truncate()
                                .child("## main...origin/main"),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .text_color(rgb_to_hsla(a.green, 1.0))
                                        .whitespace_nowrap()
                                        .child("✓"),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(colors.term_fg.alpha(0.9))
                                        .truncate()
                                        .child(
                                            i18n.msg_shared(OobeKey::ThemeTerminalPreviewStatus),
                                        ),
                                ),
                        )
                        .child(div().h(ui_rem(6.0)))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .text_color(colors.accent)
                                        .font_weight(FontWeight::BOLD)
                                        .whitespace_nowrap()
                                        .child("❯"),
                                )
                                .child(
                                    div()
                                        .text_color(colors.term_fg)
                                        .whitespace_nowrap()
                                        .child("ls"),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .overflow_hidden()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(12.0))
                                .child(
                                    div()
                                        .text_color(rgb_to_hsla(a.blue, 1.0))
                                        .whitespace_nowrap()
                                        .child("crates/"),
                                )
                                .child(
                                    div()
                                        .text_color(colors.term_fg)
                                        .whitespace_nowrap()
                                        .child("Cargo.toml"),
                                )
                                .child(
                                    div()
                                        .text_color(colors.term_fg)
                                        .whitespace_nowrap()
                                        .child("README.md"),
                                ),
                        )
                        .child(div().h(ui_rem(6.0)))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(ui_rem(6.0))
                                .child(
                                    div()
                                        .text_color(colors.accent)
                                        .font_weight(FontWeight::BOLD)
                                        .whitespace_nowrap()
                                        .child("❯"),
                                )
                                .child(
                                    div()
                                        .text_color(colors.term_fg)
                                        .whitespace_nowrap()
                                        .child("ssh prod-eu-01"),
                                )
                                .child(
                                    div()
                                        .w(ui_rem(7.0))
                                        .h(ui_rem(14.0))
                                        .rounded(ui_rem(1.5))
                                        .flex_shrink_0()
                                        .bg(colors.cursor.alpha(cursor_opacity)),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{contrast_ratio, current_locale, set_global_locale};
    use pawsh_ui::theme_runtime::accent_foreground_rgb;

    #[test]
    fn accent_button_fg_meets_wcag_aa_across_core_light_and_dark_themes() {
        for tone in [ThemeTone::Dark, ThemeTone::Light] {
            let resolved = ResolvedTheme::core_default_for_tone(tone);
            let fg_rgb = accent_foreground_rgb(resolved.palette.colors.accent);
            let ratio = contrast_ratio(fg_rgb, resolved.palette.colors.accent);
            assert!(
                ratio >= 4.5,
                "accent button contrast too low for {tone:?}: {ratio:.2}"
            );
            assert_eq!(resolved.accent_fg, rgb_to_hsla(fg_rgb, 1.0));
        }
        // Bright OS yellow/cyan accents automatically select dark ink with >= 4.5:1 contrast.
        for bright in [RgbColor::from_u32(0xFFCC00), RgbColor::from_u32(0x22D3EE)] {
            let palette = ThemePalette::core_default().with_accent(bright);
            let resolved =
                ResolvedTheme::resolve(&palette, &pawsh_core::SurfaceStyle::core_opaque());
            assert_eq!(resolved.accent_fg, rgb_to_hsla(RgbColor::BLACK, 1.0));
            assert!(contrast_ratio(accent_foreground_rgb(bright), bright) >= 4.5);
        }
        const {
            assert!(OOBE_WINDOW_WIDTH >= OOBE_MIN_WIDTH);
            assert!(OOBE_WINDOW_HEIGHT >= OOBE_MIN_HEIGHT);
        }
    }

    #[test]
    fn swatch_dot_border_boosts_contrast_for_light_and_dark_extremes() {
        let light = ResolvedTheme::core_default_for_tone(ThemeTone::Light);
        let dark = ResolvedTheme::core_default_for_tone(ThemeTone::Dark);

        let snow_on_light = swatch_dot_border(RgbColor::from_u32(0xFAFBFD), &light);
        let accent_on_light = swatch_dot_border(RgbColor::from_u32(0x2563EB), &light);
        assert!(snow_on_light.a > accent_on_light.a);

        let obsidian_on_dark = swatch_dot_border(RgbColor::from_u32(0x090B10), &dark);
        let accent_on_dark = swatch_dot_border(RgbColor::from_u32(0x60A5FA), &dark);
        assert!(obsidian_on_dark.a > accent_on_dark.a);
    }

    #[test]
    fn preview_palette_blend_interpolates_smoothly_on_balanced_and_snaps_on_low_end() {
        let dark = ThemePalette::core_default();
        let light = ThemePalette::core_light_default();
        let t0 = Instant::now();

        let mut blend = PreviewPaletteBlend::settled(&dark);
        assert!(!blend.is_animating());

        // Balanced: smoothly interpolates Hsla between dark and light palettes.
        let balanced = MotionPolicy::balanced();
        blend.retarget(&light, &balanced, t0);
        assert!(blend.is_animating());
        let mid = blend.advance_to(t0 + Duration::from_millis(60));
        let dark_c = MiniTerminalColors::from_palette(&dark);
        let light_c = MiniTerminalColors::from_palette(&light);
        assert!(mid.term_bg.l > dark_c.term_bg.l && mid.term_bg.l < light_c.term_bg.l);

        let done = blend.advance_to(t0 + Duration::from_millis(500));
        assert!(!blend.is_animating());
        assert_eq!(done.term_bg, light_c.term_bg);

        // Low-End & Off: snap immediately with zero animation frames.
        for policy in [MotionPolicy::low_end(), MotionPolicy::instant()] {
            blend.retarget(&dark, &policy, t0);
            assert!(!blend.is_animating());
            assert_eq!(blend.current.term_bg, dark_c.term_bg);
            blend.retarget(&light, &policy, t0);
            assert!(!blend.is_animating());
            assert_eq!(blend.current.term_bg, light_c.term_bg);
        }
    }

    #[gpui_kit::test]
    fn oobe_window_view_renders_all_steps_transitions_motion_presets_and_exit_handoff(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::oobe::state::{default_theme_options, full_catalog_plugin_options};
        use pawsh_ui::motion::MotionSettings;

        let finished_results: Rc<RefCell<Vec<OobeResult>>> = Rc::new(RefCell::new(Vec::new()));
        let results_sink = Rc::clone(&finished_results);

        let launch = OobeLaunchConfig {
            initial_locale: Some(Locale::En),
            system_tone: ThemeTone::Dark,
            system_accent: Some(RgbColor::from_u32(0x38BDF8)),
            system_high_contrast: pawsh_core::SystemHighContrast::inactive(),
            initial_use_system_accent: false,
            themes: default_theme_options(),
            plugins: Some(full_catalog_plugin_options()),
            initial_cursor_blink_style: CursorBlinkStyle::Solid,
            initial_motion_settings: MotionSettings::from_preset(MotionPreset::Balanced),
            motion_plugin_enabled: true,
            core_reduce_motion: None,
            os_reduce_motion: false,
            ..OobeLaunchConfig::default()
        };

        let win = cx.open_window(size(px(OOBE_WINDOW_WIDTH), px(OOBE_WINDOW_HEIGHT)), {
            move |window, cx| {
                let sink = Rc::clone(&results_sink);
                let cb: OobeFinishCallback = Box::new(move |result, _window, _cx| {
                    sink.borrow_mut().push(result);
                });
                OobeWindowView::new(launch, cb, window, cx)
            }
        });
        cx.run_until_parked();

        // 1. Initial Step 1 renders cleanly and syncs Balanced global MotionPolicy.
        let global_policy = cx.update(|cx| MotionPolicy::from_cx(cx));
        assert!(global_policy.enabled);
        assert!(global_policy.should_animate_oobe_slide());
        assert!(!cx.update(|cx| cx.reduce_motion()));

        // 2. Forward step transition (Language -> ThemeAndColors) mounts outgoing + incoming layers.
        win.update(cx, |view, _window, cx| {
            view.go_to_step(OobeStep::ThemeAndColors, cx);
            assert_eq!(view.state().step, OobeStep::ThemeAndColors);
            assert!(view.page_transition.is_transitioning());
            assert_eq!(view.page_transition.outgoing(), Some(&OobeStep::Language));
        })
        .unwrap();
        cx.run_until_parked();

        // Advance realistic GPUI animation frames past transition settle and verify Step 2 theme
        // switching blends smoothly.
        for _ in 0..45 {
            cx.executor().advance_clock(Duration::from_millis(24));
            let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
            cx.run_until_parked();
        }
        win.update(cx, |view, _window, cx| {
            assert!(!view.page_transition.is_transitioning());
            assert!(view.page_transition.outgoing().is_none());
            let opposite_mode = if view.state().preview_tone() == ThemeTone::Light {
                OobeAppearanceMode::Dark
            } else {
                OobeAppearanceMode::Light
            };
            view.set_appearance_mode(opposite_mode, cx);
            assert!(view.preview_blend.is_animating());
            view.go_to_step(OobeStep::Plugins, cx);
        })
        .unwrap();
        cx.run_until_parked();

        // 3. Switch live to Low-End PC preset -> 30fps cap, fade-only (no horizontal slide).
        win.update(cx, |view, _window, cx| {
            view.set_motion_preset(MotionPreset::LowEnd, cx);
            assert_eq!(view.motion_policy().max_fps(), Some(30.0));
            assert!(!view.motion_policy().should_animate_oobe_slide());
            view.go_to_step(OobeStep::Ready, cx);
            assert!(view.page_transition.is_transitioning());
            assert_eq!(
                view.page_transition
                    .incoming_offset(OOBE_STEP_SLIDE_PX, &view.motion_policy()),
                0.0
            );
        })
        .unwrap();
        cx.run_until_parked();

        // 4. Switch live to Off preset -> reduce_motion = true, instant step swap & zero new RAFs.
        win.update(cx, |view, _window, cx| {
            view.set_motion_preset(MotionPreset::Off, cx);
            assert!(!view.motion_policy().enabled);
            assert!(cx.reduce_motion());
        })
        .unwrap();
        cx.run_until_parked();
        // Drain any RAFs queued from the earlier Balanced frames, then transition under Off.
        let _ = win.update(cx, |_, window, cx| window.simulate_next_frame(cx));
        cx.run_until_parked();
        win.update(cx, |view, _window, cx| {
            view.go_to_step(OobeStep::ThemeAndColors, cx);
            assert!(!view.page_transition.is_transitioning());
            assert!(view.page_transition.outgoing().is_none());
        })
        .unwrap();
        cx.run_until_parked();
        let off_rafs = win
            .update(cx, |_, window, cx| window.simulate_next_frame(cx))
            .unwrap();
        assert_eq!(
            off_rafs, 0,
            "Off preset must schedule zero animation frames"
        );

        // 5. Switch back to Balanced, reach Ready, and double-trigger finish -> exit handoff runs
        //    once without double-launching and persists updated MotionSettings.
        win.update(cx, |view, window, cx| {
            view.set_motion_preset(MotionPreset::Balanced, cx);
            view.go_to_step(OobeStep::Ready, cx);
            view.finish(false, window, cx);
            // Rapid double-click must be ignored by OobeExitGuard.
            view.finish(false, window, cx);
            view.finish(true, window, cx);
            assert!(view.exit_phase.is_some());
            assert!(view.exit_guard.is_exiting_or_done());
        })
        .unwrap();
        cx.run_until_parked();
        assert!(
            finished_results.borrow().is_empty(),
            "finish callback waits for the 180ms Balanced exit handoff"
        );

        cx.executor().advance_clock(Duration::from_millis(250));
        cx.run_until_parked();
        let results = finished_results.borrow();
        assert_eq!(
            results.len(),
            1,
            "double-launch guard must invoke callback once"
        );
        assert!(!results[0].skipped);
        assert_eq!(
            results[0].motion_settings.as_ref().map(|m| m.preset),
            Some(MotionPreset::Balanced)
        );
    }

    #[gpui_kit::test]
    fn oobe_all_four_steps_layout_cleanly_at_default_and_min_sizes_in_en_and_zh(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use crate::oobe::state::{default_theme_options, full_catalog_plugin_options};
        use pawsh_ui::motion::MotionSettings;

        let prev_locale = current_locale();

        for (win_w, win_h) in [
            (OOBE_WINDOW_WIDTH, OOBE_WINDOW_HEIGHT),
            (OOBE_MIN_WIDTH, OOBE_MIN_HEIGHT),
        ] {
            for locale in [Locale::En, Locale::ZhCn] {
                let probe: BoundsProbeMap = Rc::new(RefCell::new(HashMap::new()));
                let launch = OobeLaunchConfig {
                    initial_locale: Some(locale),
                    system_tone: ThemeTone::Dark,
                    system_accent: Some(RgbColor::from_u32(0x38BDF8)),
                    system_high_contrast: pawsh_core::SystemHighContrast::inactive(),
                    initial_use_system_accent: false,
                    themes: default_theme_options(),
                    plugins: Some(full_catalog_plugin_options()),
                    initial_cursor_blink_style: CursorBlinkStyle::Solid,
                    initial_motion_settings: MotionSettings::from_preset(MotionPreset::Off),
                    motion_plugin_enabled: true,
                    core_reduce_motion: None,
                    os_reduce_motion: false,
                    initial_cloud_sync_auto_sync: false,
                    initial_cloud_sync_debounce_secs:
                        crate::oobe::state::OOBE_AUTO_SYNC_DEFAULT_SECS,
                };
                let probe_for_view = Rc::clone(&probe);
                let win = cx.open_window(size(px(win_w), px(win_h)), move |window, cx| {
                    let cb: OobeFinishCallback = Box::new(|_, _, _| {});
                    let mut view = OobeWindowView::new(launch, cb, window, cx);
                    view.attach_bounds_probe(probe_for_view);
                    view
                });
                cx.run_until_parked();

                let draw_and_check =
                    |step_label: &str,
                     win: &mut WindowHandle<OobeWindowView>,
                     cx: &mut gpui_kit::TestAppContext| {
                        probe.borrow_mut().clear();
                        cx.update_window((*win).into(), |_, window, cx| window.draw(cx).clear(cx))
                            .unwrap();
                        let ctx_tag = format!("{step_label} @ {win_w}x{win_h} {locale:?}");
                        let map = probe.borrow();
                        let titlebar = map.get("titlebar").expect(&ctx_tag);
                        assert!(
                            (f32::from(titlebar.size.height) - OOBE_TITLEBAR_HEIGHT).abs() <= 1.5,
                            "{ctx_tag}: titlebar height mismatch {}",
                            f32::from(titlebar.size.height)
                        );
                        let footer = map.get("footer").expect(&ctx_tag);
                        assert!(
                            f32::from(footer.size.height) >= 54.0,
                            "{ctx_tag}: footer height collapsed {}",
                            f32::from(footer.size.height)
                        );
                    };

                // Step 1: Language
                let mut win = win;
                win.update(cx, |view, window, cx| {
                    view.set_locale(Some(locale), window, cx);
                    view.go_to_step(OobeStep::Language, cx);
                })
                .unwrap();
                cx.run_until_parked();
                draw_and_check("step1", &mut win, cx);
                {
                    let map = probe.borrow();
                    let col = map["s1-column"];
                    assert!(f32::from(col.size.width) <= 521.0);
                    for key in ["s1-lang-auto", "s1-lang-en", "s1-lang-zh"] {
                        let b = map[key];
                        assert!(
                            f32::from(b.size.width) >= 360.0,
                            "step1 {key} too narrow at {win_w}x{win_h} {locale:?}: {}",
                            f32::from(b.size.width)
                        );
                        assert!(
                            f32::from(b.size.height) <= 92.0,
                            "step1 {key} unexpectedly tall at {win_w}x{win_h} {locale:?}: {}",
                            f32::from(b.size.height)
                        );
                    }
                }

                // Step 2: Appearance (with customize disclosure expanded)
                win.update(cx, |view, _window, cx| {
                    view.go_to_step(OobeStep::ThemeAndColors, cx);
                    view.customize_appearance_open = true;
                    cx.notify();
                })
                .unwrap();
                cx.run_until_parked();
                draw_and_check("step2", &mut win, cx);
                {
                    let map = probe.borrow();
                    let left = map["s2-left"];
                    let preview = map["s2-preview"];
                    assert!(
                        f32::from(left.size.width) >= 320.0,
                        "step2 left too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(left.size.width)
                    );
                    assert!(
                        f32::from(preview.size.width) >= 240.0,
                        "step2 preview too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(preview.size.width)
                    );
                    let right_edge = f32::from(preview.origin.x + preview.size.width);
                    assert!(
                        right_edge <= win_w + 1.0,
                        "step2 preview overflows viewport at {win_w}x{win_h} {locale:?}: {right_edge}"
                    );
                    let t0 = map["s2-theme-0"];
                    assert!(
                        f32::from(t0.size.width) >= 140.0,
                        "step2 theme card too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(t0.size.width)
                    );
                }

                // Step 3: Workspace Setup (with individual plugins expanded)
                win.update(cx, |view, _window, cx| {
                    view.go_to_step(OobeStep::Plugins, cx);
                    view.customize_plugins_open = true;
                    cx.notify();
                })
                .unwrap();
                cx.run_until_parked();
                draw_and_check("step3", &mut win, cx);
                {
                    let map = probe.borrow();
                    for key in ["s3-profile-0", "s3-profile-1", "s3-profile-2"] {
                        let b = map[key];
                        assert!(
                            f32::from(b.size.width) >= 180.0,
                            "step3 {key} too narrow at {win_w}x{win_h} {locale:?}: {}",
                            f32::from(b.size.width)
                        );
                    }
                    let p0 = map["s3-plugin-row-0"];
                    assert!(
                        f32::from(p0.size.width) >= 400.0,
                        "step3 plugin row too narrow at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(p0.size.width)
                    );
                    assert!(
                        f32::from(p0.size.height) <= 96.0,
                        "step3 plugin row unexpectedly tall at {win_w}x{win_h} {locale:?}: {}",
                        f32::from(p0.size.height)
                    );
                }

                // Step 4: Ready summary table
                win.update(cx, |view, _window, cx| {
                    view.go_to_step(OobeStep::Ready, cx);
                })
                .unwrap();
                cx.run_until_parked();
                draw_and_check("step4", &mut win, cx);
                {
                    let map = probe.borrow();
                    let col = map["s4-column"];
                    assert!(f32::from(col.size.width) <= 561.0);
                    for key in [
                        "s4-row-lang",
                        "s4-row-theme",
                        "s4-row-features",
                        "s4-row-motion",
                    ] {
                        let b = map[key];
                        assert!(
                            f32::from(b.size.width) >= 400.0,
                            "step4 {key} too narrow at {win_w}x{win_h} {locale:?}: {}",
                            f32::from(b.size.width)
                        );
                        assert!(
                            f32::from(b.size.height) <= 68.0,
                            "step4 {key} unexpectedly tall at {win_w}x{win_h} {locale:?}: {}",
                            f32::from(b.size.height)
                        );
                    }
                }
            }
        }

        set_global_locale(prev_locale);
    }
}
