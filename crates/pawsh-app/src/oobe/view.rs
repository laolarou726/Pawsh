//! Dedicated 4-step GPUI 0.3 Out-of-Box Experience (OOBE) first-run setup window
//! (`880 × 620`, custom drag titlebar, responsive & scrollable, live locale & theme preview,
//! directional zero-reflow step transitions, reusable `pawsh-components`, and low-end PC presets).

use crate::oobe::i18n::ensure_oobe_i18n_registered;
use crate::oobe::state::{
    OOBE_ACCENT_SWATCHES, OOBE_BG_PRESETS, OOBE_CURSOR_PRESETS, OOBE_MOTION_PRESETS,
    OobeAppearanceMode, OobeExitGuard, OobeLaunchConfig, OobePluginCategory, OobePluginOption,
    OobePresetBundle, OobeResult, OobeState, OobeStep, OobeThemeOption, dependency_label_key,
    oobe_exit_duration, oobe_motion_preset_hint_key, oobe_motion_preset_label_key,
};
use crate::terminal_pane::font_plan::{font_from_plan, resolve_window_font_plan};
use crate::workspace_hub::AppSharedContext;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, ElementId, FocusHandle, Focusable, Font,
    FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement,
    Render, SharedString, StatefulInteractiveElement, Styled, Subscription, Task, TitlebarOptions,
    Window, WindowBackgroundAppearance, WindowControlArea, WindowHandle, WindowOptions, div, point,
    px, rgba, size,
};
use pawsh_config::default_font_fallbacks;
use pawsh_core::{
    CursorBlinkStyle, I18nSnapshot, Locale, RgbColor, ThemePalette, ThemeTone, global_i18n,
    relative_luminance,
};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, CardRow, Chip, ControlSize, EmptyState, Icon,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SelectableCard, StepDots,
    StepItem, Stepper, SwatchPill, Switch, Tone,
};
use pawsh_ui::icons::{ICON_INLINE, ICON_SECTION, ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use pawsh_ui::motion::{
    EasingCurve, MotionChannel, MotionExt, MotionPolicy, MotionPreset, MotionTokens,
    PageTransitionController, PrepaintMotionElement, PresenceController, SmoothScrollExt,
    SpringPreset, TransitionDirection, TransitionPreset, detect_os_reduce_motion, lerp_f32,
    lerp_hsla, with_hover_motion, with_motion_value,
};
#[cfg(not(test))]
use pawsh_ui::spawn_system_accent_watcher;
use pawsh_ui::theme_runtime::{GlassTokens, ResolvedTheme, rgb_to_hsla};
use pawsh_ui::widgets::WhenExt;
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
use pawsh_ui::window_chrome::{
    appearance_tone, handle_titlebar_drag_mouse_down, pawsh_window_options,
    render_client_resize_handles,
};
use pawsh_ui::{SystemAccentWatcher, detect_system_accent};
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

const OOBE_TITLEBAR_HEIGHT: f32 = 42.0;
const OOBE_STEP_SLIDE_PX: f32 = 36.0;
const OOBE_EXIT_LIFT_PX: f32 = 12.0;
const PREVIEW_BLEND_BASE_MS: u64 = 180;

/// Callback invoked once when the user completes (`Launch Pawsh`) or skips (`Skip Setup`) OOBE.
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
    let title = global_i18n().t("oobe.window.title").into_owned();
    options.titlebar = Some(TitlebarOptions {
        title: Some(title.into()),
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
) -> Task<anyhow::Result<WindowHandle<OobeWindowView>>> {
    ensure_oobe_i18n_registered();
    let options = oobe_window_options(cx);
    let opening = cx.open_window(options, move |window, cx| {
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
            let next_accent = detect_system_accent();
            let next_os_reduce = detect_os_reduce_motion();
            let mut theme_changed = false;
            let mut motion_changed = false;

            if this.state.system_tone != next_tone {
                this.state.set_system_tone(next_tone);
                theme_changed = true;
            }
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
        });

        let activation_sub = cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() {
                return;
            }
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
        self.theme = self.state.resolve_preview_theme();
        let now = cx.background_executor().now();
        self.preview_blend
            .retarget(&self.state.preview_palette(), &self.motion, now);
    }

    fn set_locale(&mut self, locale: Option<Locale>, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.set_locale(locale);
        window.set_window_title(&global_i18n().t("oobe.window.title"));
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

    fn set_motion_preset(&mut self, preset: MotionPreset, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || !self.state.motion_plugin_enabled {
            return;
        }
        self.state.set_motion_preset(preset);
        self.sync_motion(cx);
        cx.notify();
    }

    fn cycle_motion_preset(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() || !self.state.motion_plugin_enabled {
            return;
        }
        self.state.cycle_motion_preset();
        self.sync_motion(cx);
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

    fn enable_all_plugins(&mut self, cx: &mut Context<Self>) {
        if self.exit_guard.is_exiting_or_done() {
            return;
        }
        self.state.enable_all_plugins();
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

    fn go_to_step(&mut self, step: OobeStep, cx: &mut Context<Self>) {
        self.transition_to_step(step, cx);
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

    fn render_titlebar(
        &self,
        i18n: &I18nSnapshot,
        glass: &GlassTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let is_exiting = self.exit_guard.is_exiting_or_done();

        let mut bar = div()
            .id("oobe-titlebar")
            .h(px(OOBE_TITLEBAR_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .bg(glass.titlebar_bg)
            .border_b_1()
            .border_color(glass.divider)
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

        // Brand emblem + title
        bar = bar.child(
            div()
                .h_full()
                .min_w_0()
                .flex_shrink(1.0)
                .overflow_hidden()
                .pl(px(if cfg!(target_os = "macos") { 6.0 } else { 14.0 }))
                .pr(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .window_control_area(WindowControlArea::Drag)
                .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .child("Pawsh"),
                )
                .child(
                    div()
                        .w(px(1.0))
                        .h(px(12.0))
                        .flex_shrink_0()
                        .bg(glass.divider),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(i18n.t("oobe.header.subtitle").into_owned()),
                ),
        );

        // Flexible drag spacer
        bar = bar.child(
            div()
                .id("oobe-titlebar-drag-spacer")
                .flex_1()
                .min_w(px(24.0))
                .h_full()
                .window_control_area(WindowControlArea::Drag),
        );

        // Right-side compact Low-End / Motion quick-cycle pill (accessible from Step 1 onward)
        if self.state.motion_plugin_enabled {
            let preset = self.state.effective_motion_preset();
            let preset_name = i18n.t(oobe_motion_preset_label_key(preset));
            let label = i18n.t_args("oobe.motion.header_label", &[("preset", &preset_name)]);
            let icon = match preset {
                MotionPreset::Ultra | MotionPreset::Balanced => IconName::Sparkles,
                MotionPreset::LowEnd | MotionPreset::Minimal => IconName::Zap,
                MotionPreset::Off => IconName::Sliders,
            };
            let is_low_power = matches!(
                preset,
                MotionPreset::LowEnd | MotionPreset::Minimal | MotionPreset::Off
            );
            let weak = cx.weak_entity();
            let motion_btn = Button::new("oobe-header-motion", label, ct)
                .variant(if is_low_power {
                    ButtonVariant::Subtle
                } else {
                    ButtonVariant::Ghost
                })
                .size(ControlSize::Xs)
                .icon(icon)
                .disabled(is_exiting)
                .tooltip(i18n.t("oobe.motion.header_tooltip").into_owned())
                .motion(policy)
                .on_click(move |_, cx| {
                    let _ = weak.update(cx, OobeWindowView::cycle_motion_preset);
                });

            bar = bar.child(
                div()
                    .mr(px(4.0))
                    .flex_shrink_0()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(motion_btn),
            );
        }

        // Right-side Skip Setup button
        let weak_skip = cx.weak_entity();
        let skip_btn = Button::new(
            "oobe-header-skip",
            i18n.t("oobe.action.skip_setup").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Xs)
        .disabled(is_exiting)
        .motion(policy)
        .on_click(move |window, cx| {
            let _ = weak_skip.update(cx, |this, cx| this.finish(true, window, cx));
        });

        bar = bar.child(
            div()
                .mr(px(if cfg!(target_os = "macos") { 12.0 } else { 8.0 }))
                .flex_shrink_0()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(skip_btn),
        );

        // Non-macOS Window Close button
        #[cfg(not(target_os = "macos"))]
        {
            let close_hover_bg: Hsla = if cfg!(target_os = "windows") {
                rgba(0xE81123FF).into()
            } else {
                rgb_to_hsla(theme.palette.colors.danger, 0.88)
            };
            let close_active_bg: Hsla = if cfg!(target_os = "windows") {
                rgba(0xC50F1FFF).into()
            } else {
                rgb_to_hsla(theme.palette.colors.danger, 1.0)
            };
            let close_hover_fg = rgb_to_hsla(RgbColor::WHITE, 0.98);
            let ctrl_w = if cfg!(target_os = "windows") {
                px(46.0)
            } else {
                px(30.0)
            };
            let close_tip = i18n.t("core.tooltip.close_window").into_owned();
            let comp_copy = *ct;
            let text_muted = theme.text_muted;
            let close_btn =
                with_hover_motion("oobe-win-close-hover", true, &policy, move |hover_t| {
                    let bg = lerp_hsla(rgba(0x00000000).into(), close_hover_bg, hover_t);
                    let fg = lerp_hsla(text_muted, close_hover_fg, hover_t);
                    div()
                        .id("oobe-win-close")
                        .w(ctrl_w)
                        .when(cfg!(target_os = "windows"), Styled::h_full)
                        .when(!cfg!(target_os = "windows"), |d| {
                            d.h(px(28.0)).mr(px(8.0)).rounded(px(6.0))
                        })
                        .bg(bg)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .window_control_area(WindowControlArea::Close)
                        .tooltip(pawsh_ui::components::TooltipView::for_text(
                            close_tip, &comp_copy, policy,
                        ))
                        .active(move |s| s.bg(close_active_bg))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(|_, window, _| window.remove_window())
                        .child(render_icon(IconName::Close, ICON_SM, fg))
                });
            bar = bar.child(close_btn);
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
                StepItem::new(i18n.t(step.short_label_key()).into_owned())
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

        let bar = div()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .px(px(24.0))
            .py(px(11.0))
            .bg(theme.surface)
            .border_b_1()
            .border_color(theme.divider_hairline)
            .child(div().w_full().max_w(px(760.0)).mx_auto().child(stepper));

        if self.motion.should_animate_oobe_slide() {
            bar.motion_enter(
                "oobe-stepper-entrance",
                &self.motion,
                TransitionPreset::Slide { dx: 0.0, dy: -6.0 },
            )
        } else {
            bar.motion_enter(
                "oobe-stepper-entrance",
                &self.motion,
                TransitionPreset::Fade,
            )
        }
    }

    fn render_step_heading(&self, step: OobeStep, i18n: &I18nSnapshot) -> AnyElement {
        let theme = self.theme.as_ref();

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(20.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.text)
                    .child(i18n.t(step.title_key()).into_owned()),
            )
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(theme.text_muted)
                    .child(i18n.t(step.subtitle_key()).into_owned()),
            )
            .into_any_element()
    }

    fn render_step_body(
        &self,
        step: OobeStep,
        ctx: StepRenderCtx,
        preview_colors: MiniTerminalColors,
        i18n: &I18nSnapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match step {
            OobeStep::Language => self.render_step_language(ctx, i18n, cx),
            OobeStep::ThemeAndColors => {
                self.render_step_theme_and_colors(ctx, preview_colors, i18n, window, cx)
            }
            OobeStep::Plugins => self.render_step_plugins(ctx, i18n, cx),
            OobeStep::Ready => self.render_step_ready(ctx, i18n, cx),
        }
    }

    fn render_step_language(
        &self,
        ctx: StepRenderCtx,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let detected = Locale::detect_system();
        let auto_badge = i18n.t_args(
            "oobe.lang.follow_system.badge",
            &[("locale", detected.native_name())],
        );

        let cards: [(
            Option<Locale>,
            &str,
            String,
            String,
            String,
            Option<IconName>,
        ); 3] = [
            (
                None,
                "auto",
                i18n.t("oobe.lang.follow_system.title").into_owned(),
                i18n.t("oobe.lang.follow_system.desc").into_owned(),
                auto_badge,
                Some(IconName::Sparkles),
            ),
            (
                Some(Locale::En),
                "en",
                i18n.t("oobe.lang.en.title").into_owned(),
                i18n.t("oobe.lang.en.desc").into_owned(),
                i18n.t("oobe.lang.en.preview").into_owned(),
                None,
            ),
            (
                Some(Locale::ZhCn),
                "zh",
                i18n.t("oobe.lang.zh.title").into_owned(),
                i18n.t("oobe.lang.zh.desc").into_owned(),
                i18n.t("oobe.lang.zh.preview").into_owned(),
                None,
            ),
        ];

        let mut cards_row = CardRow::new().gap(14.0);

        let active_badge_text = i18n.t("oobe.lang.selected_badge").into_owned();

        for (idx, (choice, slug, title, desc, preview, icon)) in cards.into_iter().enumerate() {
            let selected = self.state.locale == choice;
            let emblem_bg = if selected {
                theme.accent
            } else {
                theme.control_active_bg
            };
            let emblem_fg = if selected {
                theme.accent_fg
            } else {
                theme.text
            };

            let emblem = div()
                .w(px(40.0))
                .h(px(40.0))
                .rounded(px(ct.radius_lg))
                .flex_shrink_0()
                .bg(emblem_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(match icon {
                    Some(ic) => render_icon(ic, ICON_SECTION, emblem_fg).into_any_element(),
                    None => div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(emblem_fg)
                        .child(if choice == Some(Locale::ZhCn) {
                            "中"
                        } else {
                            "EN"
                        })
                        .into_any_element(),
                });

            let mut top_row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(emblem);

            if selected {
                top_row = top_row.child(
                    Badge::new(active_badge_text.clone(), ct)
                        .tone(Tone::Accent)
                        .solid(true)
                        .icon(IconName::Check),
                );
            }

            let mut card = SelectableCard::new(format!("oobe-lang-card-{slug}"), selected, ct)
                .padding(16.0)
                .radius(12.0)
                .fill_height(true)
                .motion(policy);

            if ctx.interactive {
                let weak = cx.weak_entity();
                card = card.on_click(move |window, cx| {
                    let _ = weak.update(cx, |this, cx| this.set_locale(choice, window, cx));
                });
            }

            let card_inner = div()
                .w_full()
                .flex_grow_1()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .child(top_row)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_grow_1()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(theme.text_muted)
                                .child(desc),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(px(ct.radius_sm))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.subtle_border)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if selected {
                            theme.accent
                        } else {
                            theme.text_muted
                        })
                        .whitespace_nowrap()
                        .truncate()
                        .child(preview),
                );

            let card_slot = div()
                .w_full()
                .h_full()
                .min_w_0()
                .flex()
                .flex_row()
                .items_stretch()
                .child(card.child(card_inner));

            cards_row = cards_row.child(self.wrap_stagger(
                ctx.stagger_id("oobe-s1-card", (idx + 1) as u64),
                idx + 1,
                10.0,
                ctx,
                card_slot,
            ));
        }

        // Welcome hero emblem strip
        let hero_banner = Card::new(ct)
            .padding(16.0)
            .radius(12.0)
            .motion(policy)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.0))
                    .child(
                        div()
                            .w(px(46.0))
                            .h(px(46.0))
                            .rounded(px(12.0))
                            .flex_shrink_0()
                            .bg(theme.accent_subtle_bg)
                            .border_1()
                            .border_color(rgb_to_hsla(theme.palette.colors.accent, 0.35))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(IconName::Pawsh, 24.0, theme.accent)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(i18n.t("oobe.step.1.title").into_owned()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme.text_muted)
                                    .child(i18n.t("oobe.step.1.subtitle").into_owned()),
                            ),
                    ),
            );

        let keyboard_tip = Banner::new(
            "oobe-lang-tip",
            i18n.t("oobe.lang.live_hint").into_owned(),
            ct,
        )
        .tone(Tone::Neutral)
        .icon(IconName::Command)
        .motion(policy);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(self.wrap_stagger(
                ctx.stagger_id("oobe-s1-hero", 0),
                0,
                8.0,
                ctx,
                div().w_full().child(hero_banner),
            ))
            .child(cards_row)
            .child(self.wrap_stagger(
                ctx.stagger_id("oobe-s1-tip", 4),
                4,
                6.0,
                ctx,
                div().w_full().child(keyboard_tip),
            ))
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
        let tone_str = match preview_tone {
            ThemeTone::Dark => i18n.t("oobe.theme.tone.dark"),
            ThemeTone::Light => i18n.t("oobe.theme.tone.light"),
        };
        let preview_badge = if self.state.appearance_mode == OobeAppearanceMode::FollowSystem {
            i18n.t_args(
                "oobe.theme.preview_badge.follow",
                &[("tone", tone_str.as_ref())],
            )
        } else {
            i18n.t_args(
                "oobe.theme.preview_badge.fixed",
                &[("tone", tone_str.as_ref())],
            )
        };

        // 1. Appearance Mode segmented selector (spring-gliding active pill)
        let mode_items: Vec<SegmentedItem> = OobeAppearanceMode::ALL
            .into_iter()
            .map(|mode| SegmentedItem::new(i18n.t(mode.label_key()).into_owned()))
            .collect();
        let active_mode_idx = OobeAppearanceMode::ALL
            .iter()
            .position(|&m| m == self.state.appearance_mode)
            .unwrap_or(0);
        let mut mode_ctrl =
            SegmentedControl::new("oobe-appearance-mode", mode_items, active_mode_idx, ct)
                .pill_style(SegmentedPillStyle::Accent)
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

        let mode_bar = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.0))
                    .max_w(px(340.0))
                    .child(mode_ctrl),
            )
            .child(
                Badge::new(preview_badge, ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Sm),
            );

        // 2. Follow-System paired Light/Dark quick-preview strip (animated presence reveal)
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

            let strip_card = Card::new(ct).padding(8.0).radius(9.0).motion(policy).child(
                div()
                    .w_full()
                    .px(px(4.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.0))
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(i18n.t("oobe.theme.pair.editing_hint").into_owned()),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(6.0))
                            .flex_shrink_0()
                            .child(self.render_pair_preview_pill(
                                "oobe-preview-dark-pair",
                                format!("{}: {}", i18n.t("oobe.theme.pair.dark_label"), dark_name),
                                previewing_dark,
                                ThemeTone::Dark,
                                strip_interactive,
                                cx,
                            ))
                            .child(self.render_pair_preview_pill(
                                "oobe-preview-light-pair",
                                format!(
                                    "{}: {}",
                                    i18n.t("oobe.theme.pair.light_label"),
                                    light_name
                                ),
                                !previewing_dark,
                                ThemeTone::Light,
                                strip_interactive,
                                cx,
                            )),
                    ),
            );

            let dy = if policy.should_animate_oobe_slide() {
                (1.0 - follow_p) * -6.0
            } else {
                0.0
            };
            let mut container = div().w_full().overflow_hidden().opacity(follow_p);
            if follow_p < 0.999 {
                container = container.max_h(px(lerp_f32(0.0, 96.0, follow_p)));
            }
            Some(
                PrepaintMotionElement::new(
                    container.child(strip_card),
                    point(px(0.0), px(dy)),
                    true,
                )
                .into_any_element(),
            )
        } else {
            None
        };

        // 3. Visual theme card grid (3 columns when >= 3 themes, 2 columns otherwise)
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
        let cols = if visible_themes.len() >= 3 { 3 } else { 2 };

        let mut grid = div().w_full().flex().flex_col().gap(px(8.0));
        for (row_idx, chunk) in visible_themes.chunks(cols).enumerate() {
            let mut row = CardRow::new().gap(8.0);
            for (col_idx, opt) in chunk.iter().enumerate() {
                row = row.child(self.render_theme_card(
                    row_idx * cols + col_idx,
                    opt,
                    ctx.interactive,
                    i18n,
                    cx,
                ));
            }
            for _ in chunk.len()..cols {
                row = row.child(div().w_full());
            }
            grid = grid.child(row);
        }

        // 4. Color Customization + Motion Preset Strip
        let customization = self.render_color_customization_strip(ctx.interactive, i18n, cx);

        // 5. Live Mini Terminal Preview Box (with smooth Hsla color blending)
        let terminal_preview = self.render_live_terminal_preview(preview_colors, i18n, window, cx);

        let mut header_block = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_step_heading(OobeStep::ThemeAndColors, i18n))
            .child(mode_bar);
        if let Some(strip) = follow_pair_strip {
            header_block = header_block.child(strip);
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s2-head", 0), 0, 8.0, ctx, header_block))
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s2-grid", 1), 1, 10.0, ctx, grid))
            .child(self.wrap_stagger(
                ctx.stagger_id("oobe-s2-cust", 2),
                2,
                10.0,
                ctx,
                div().w_full().child(customization),
            ))
            .child(self.wrap_stagger(
                ctx.stagger_id("oobe-s2-term", 3),
                3,
                10.0,
                ctx,
                div().w_full().child(terminal_preview),
            ))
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
        let mut chip = Chip::new(id, label, &self.theme.components)
            .active(active)
            .bordered(true)
            .size(ControlSize::Xs)
            .motion(self.motion);
        if interactive {
            let weak = cx.weak_entity();
            chip = chip.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.set_follow_preview_tone(tone, cx));
            });
        }
        chip.into_any_element()
    }

    fn render_theme_card(
        &self,
        card_idx: usize,
        opt: &OobeThemeOption,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let is_dark_pair = opt.tone == ThemeTone::Dark && self.state.dark_theme_id == opt.id;
        let is_light_pair = opt.tone == ThemeTone::Light && self.state.light_theme_id == opt.id;
        let is_previewed = self.state.preview_theme_id() == opt.id;
        let is_selected = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => is_dark_pair || is_light_pair,
            OobeAppearanceMode::Dark => is_dark_pair,
            OobeAppearanceMode::Light => is_light_pair,
        };

        let badge_text = if self.state.appearance_mode == OobeAppearanceMode::FollowSystem {
            if is_dark_pair {
                i18n.t("oobe.theme.pair.dark_label").into_owned()
            } else if is_light_pair {
                i18n.t("oobe.theme.pair.light_label").into_owned()
            } else if opt.tone == ThemeTone::Light {
                i18n.t("oobe.theme.tone.light").into_owned()
            } else {
                i18n.t("oobe.theme.tone.dark").into_owned()
            }
        } else if opt.tone == ThemeTone::Light {
            i18n.t("oobe.theme.tone.light").into_owned()
        } else {
            i18n.t("oobe.theme.tone.dark").into_owned()
        };

        let c = &opt.palette.colors;
        let a = &opt.palette.ansi;
        let dot_colors = [c.accent, a.red, a.green, a.yellow, a.cyan, a.magenta];
        let dot_ring = if opt.palette.is_light {
            rgb_to_hsla(RgbColor::new(15, 23, 42), 0.14)
        } else {
            rgb_to_hsla(RgbColor::WHITE, 0.16)
        };

        let mut dots = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .flex_shrink_0();
        for rgb in dot_colors {
            dots = dots.child(
                div()
                    .w(px(11.0))
                    .h(px(11.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(rgb, 1.0))
                    .border_1()
                    .border_color(dot_ring),
            );
        }

        // Miniature window preview strip
        let preview_strip = div()
            .w_full()
            .h(px(22.0))
            .rounded(px(6.0))
            .overflow_hidden()
            .border_1()
            .border_color(rgb_to_hsla(c.border, 0.75))
            .bg(rgb_to_hsla(c.term_bg, 1.0))
            .px(px(7.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(dots)
            .child(
                div()
                    .w(px(18.0))
                    .h(px(4.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(c.accent, 0.95)),
            );

        let mut card = SelectableCard::new(
            ElementId::from(("oobe-theme-card", card_idx)),
            is_previewed || is_selected,
            ct,
        )
        .padding(10.0)
        .radius(10.0)
        .fill_height(true)
        .motion(self.motion);

        if interactive {
            let target_id = opt.id.clone();
            let weak = cx.weak_entity();
            card = card.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.select_theme(&target_id, cx));
            });
        }

        let badge = Badge::new(badge_text, ct)
            .tone(if is_selected {
                Tone::Accent
            } else {
                Tone::Neutral
            })
            .solid(is_previewed);

        card.child(
            div()
                .w_full()
                .flex_grow_1()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(12.0))
                                .font_weight(if is_selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .truncate()
                                .child(opt.name.clone()),
                        )
                        .child(badge),
                )
                .child(preview_strip),
        )
        .into_any_element()
    }

    fn render_color_customization_strip(
        &self,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;

        // Accent color swatches: "System Accent" + curated swatches using SwatchPill
        let mut accent_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        if let Some(sys_rgb) = self.state.system_accent {
            let active = self.state.use_system_accent;
            let label = format!(
                "{} · {}",
                i18n.t("oobe.theme.accent.system"),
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
            .label(i18n.t("oobe.theme.accent.system").into_owned())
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
            .label(i18n.t(swatch.label_key).into_owned())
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

        // Terminal Background tint presets
        let mut bg_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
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
            .label(i18n.t(swatch.label_key).into_owned())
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

        // Cursor tint presets (including "Match Accent" convenience swatch)
        let effective_accent = self.state.preview_palette().colors.accent;
        let mut cursor_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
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
            .label(i18n.t(swatch.label_key).into_owned())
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
        .label(i18n.t("oobe.theme.cursor.accent").into_owned())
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

        // Cursor blink animation segmented control
        let blink_items: Vec<SegmentedItem> = CursorBlinkStyle::ALL
            .into_iter()
            .map(|style| {
                let key = match style {
                    CursorBlinkStyle::Solid => "oobe.theme.blink.solid",
                    CursorBlinkStyle::StepBlink => "oobe.theme.blink.step_blink",
                    CursorBlinkStyle::SmoothFade => "oobe.theme.blink.smooth_fade",
                    CursorBlinkStyle::Pulse => "oobe.theme.blink.pulse",
                };
                SegmentedItem::new(i18n.t(key).into_owned())
            })
            .collect();
        let active_blink_idx = CursorBlinkStyle::ALL
            .iter()
            .position(|&s| s == self.state.cursor_blink_style)
            .unwrap_or(1);
        let mut blink_ctrl =
            SegmentedControl::new("oobe-blink-segmented", blink_items, active_blink_idx, ct)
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

        let mut card_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(SectionHeader::new(
                i18n.t("oobe.theme.customize.section").into_owned(),
                ct,
            ))
            .child(labeled_customization_row(
                i18n.t("oobe.theme.accent.label").into_owned(),
                accent_row.into_any_element(),
                theme,
            ))
            .child(labeled_customization_row(
                i18n.t("oobe.theme.bg.label").into_owned(),
                bg_row.into_any_element(),
                theme,
            ))
            .child(labeled_customization_row(
                i18n.t("oobe.theme.cursor.label").into_owned(),
                cursor_row.into_any_element(),
                theme,
            ))
            .child(labeled_customization_row(
                i18n.t("oobe.theme.blink.label").into_owned(),
                div()
                    .w_full()
                    .max_w(px(460.0))
                    .child(blink_ctrl)
                    .into_any_element(),
                theme,
            ));

        // Motion & Low-End PC Performance row (shown whenever motion plugin is compiled & allowed)
        if self.state.motion_plugin_enabled {
            let eff_preset = self.state.effective_motion_preset();
            let motion_items: Vec<SegmentedItem> = OOBE_MOTION_PRESETS
                .into_iter()
                .map(|p| {
                    let icon = match p {
                        MotionPreset::Ultra | MotionPreset::Balanced => IconName::Sparkles,
                        MotionPreset::LowEnd | MotionPreset::Minimal => IconName::Zap,
                        MotionPreset::Off => IconName::Sliders,
                    };
                    SegmentedItem::new(i18n.t(oobe_motion_preset_label_key(p)).into_owned())
                        .icon(icon)
                })
                .collect();
            let active_motion_idx = match eff_preset {
                MotionPreset::Ultra => 0,
                MotionPreset::Balanced => 1,
                MotionPreset::LowEnd | MotionPreset::Minimal => 2,
                MotionPreset::Off => 3,
            };
            let mut motion_ctrl =
                SegmentedControl::new("oobe-motion-segmented", motion_items, active_motion_idx, ct)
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

            let hint_key = if self.state.is_os_reduced_motion_active() {
                "oobe.motion.os_reduced_hint"
            } else {
                oobe_motion_preset_hint_key(eff_preset)
            };
            let motion_block = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(div().w_full().max_w(px(460.0)).child(motion_ctrl))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.text_muted)
                        .child(i18n.t(hint_key).into_owned()),
                );
            card_col = card_col.child(labeled_customization_row(
                i18n.t("oobe.motion.section").into_owned(),
                motion_block.into_any_element(),
                theme,
            ));
        }

        Card::new(ct)
            .padding(12.0)
            .radius(10.0)
            .motion(policy)
            .child(card_col)
            .into_any_element()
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
                .gap(px(16.0))
                .child(self.render_step_heading(OobeStep::Plugins, i18n))
                .child(
                    Card::new(ct)
                        .padding(10.0)
                        .radius(12.0)
                        .motion(policy)
                        .child(
                            EmptyState::new(
                                i18n.t("oobe.plugins.core_only.title").into_owned(),
                                ct,
                            )
                            .description(i18n.t("oobe.plugins.core_only.desc").into_owned())
                            .icon(IconName::Terminal)
                            .motion(policy),
                        ),
                )
                .into_any_element();
        }

        // Preset pills row + selected count badge
        let mut presets_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));

        for preset in OobePresetBundle::ALL {
            let is_active = active_preset == Some(preset);
            let mut btn = Button::new(
                SharedString::from(format!("oobe-preset-{preset:?}")),
                i18n.t(preset.label_key()).into_owned(),
                ct,
            )
            .variant(if is_active {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Secondary
            })
            .size(ControlSize::Sm)
            .motion(policy);
            if ctx.interactive {
                let weak = cx.weak_entity();
                btn = btn.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.apply_preset(preset, cx));
                });
            }
            presets_row = presets_row.child(btn);
        }

        // Dedicated "All On" quick action button (matching sibling preset buttons)
        let all_on = enabled == total;
        let mut all_on_btn = Button::new(
            "oobe-preset-all-on",
            i18n.t("oobe.plugins.preset.all_on").into_owned(),
            ct,
        )
        .variant(if all_on {
            ButtonVariant::Primary
        } else {
            ButtonVariant::Secondary
        })
        .size(ControlSize::Sm)
        .motion(policy);
        if ctx.interactive {
            let weak = cx.weak_entity();
            all_on_btn = all_on_btn.on_click(move |_, cx| {
                let _ = weak.update(cx, OobeWindowView::enable_all_plugins);
            });
        }
        presets_row = presets_row.child(all_on_btn);

        let enabled_str = enabled.to_string();
        let total_str = total.to_string();
        let count_label = i18n.t_args(
            "oobe.plugins.selected_count",
            &[("enabled", &enabled_str), ("total", &total_str)],
        );

        let toolbar = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(presets_row)
            .child(
                Badge::new(count_label, ct)
                    .tone(Tone::Accent)
                    .size(ControlSize::Sm),
            );

        // Categorized 2-column plugin grid (stagger categories, never individual 16 rows)
        let mut categories_col = div().w_full().flex().flex_col().gap(px(14.0));
        let mut visible_cat_ix = 0usize;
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
            visible_cat_ix += 1;
            let (cat_enabled, cat_total) = self.state.category_counts(category);
            let cat_en_s = cat_enabled.to_string();
            let cat_tot_s = cat_total.to_string();
            let cat_count = i18n.t_args(
                "oobe.plugins.cat.count",
                &[("enabled", &cat_en_s), ("total", &cat_tot_s)],
            );

            let cat_header = SectionHeader::new(i18n.t(category.label_key()).into_owned(), ct)
                .icon(category.icon())
                .trailing(cat_count);

            let mut cat_grid = div().w_full().flex().flex_col().gap(px(8.0));
            for pair in items.chunks(2) {
                let mut row = CardRow::new().gap(8.0);
                for &(idx, plugin) in pair {
                    row =
                        row.child(self.render_plugin_card(idx, plugin, ctx.interactive, i18n, cx));
                }
                if pair.len() == 1 {
                    row = row.child(div().w_full());
                }
                cat_grid = cat_grid.child(row);
            }

            let cat_block = div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(cat_header)
                .child(cat_grid);
            categories_col = categories_col.child(self.wrap_stagger(
                ctx.stagger_id("oobe-s3-cat", visible_cat_ix as u64),
                visible_cat_ix,
                8.0,
                ctx,
                cat_block,
            ));
        }

        let top_block = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_step_heading(OobeStep::Plugins, i18n))
            .child(toolbar);

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s3-top", 0), 0, 8.0, ctx, top_block))
            .child(categories_col)
            .into_any_element()
    }

    fn render_plugin_card(
        &self,
        idx: usize,
        plugin: &OobePluginOption,
        interactive: bool,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let enabled = self.state.is_plugin_enabled(&plugin.id);

        let icon_box = div()
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(7.0))
            .flex_shrink_0()
            .bg(if enabled {
                theme.accent_subtle_bg
            } else {
                theme.pill_bg
            })
            .flex()
            .items_center()
            .justify_center()
            .child(render_icon(
                plugin.icon(),
                ICON_SM,
                if enabled {
                    theme.accent
                } else {
                    theme.text_muted
                },
            ));

        // Reusable spring-animated Switch (passive inside clickable SelectableCard)
        let toggle = Switch::new(("oobe-plugin-sw", idx), enabled, ct)
            .size(ControlSize::Sm)
            .passive()
            .motion(policy);

        // Tags row: Recommended badge + feature tags + dependency badges
        let mut tags_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(4.0));

        if plugin.recommended {
            tags_row = tags_row.child(
                Badge::new(i18n.t("oobe.plugins.badge.recommended").into_owned(), ct)
                    .tone(Tone::Accent),
            );
        }

        for tag_key in &plugin.feature_tags {
            tags_row = tags_row.child(Badge::new(i18n.t(tag_key).into_owned(), ct));
        }

        for dep_id in &plugin.dependencies {
            let dep_missing = enabled && !self.state.is_plugin_enabled(dep_id);
            let dep_name = i18n.t(dependency_label_key(dep_id));
            let dep_text =
                i18n.t_args("oobe.plugins.badge.requires", &[("dep", dep_name.as_ref())]);
            tags_row = tags_row.child(Badge::new(dep_text, ct).tone(if dep_missing {
                Tone::Warning
            } else {
                Tone::Neutral
            }));
        }

        let mut card = SelectableCard::new(ElementId::from(("oobe-plugin-card", idx)), enabled, ct)
            .padding(10.0)
            .radius(10.0)
            .fill_height(true)
            .motion(policy);

        if interactive {
            let plugin_id = plugin.id.clone();
            let weak = cx.weak_entity();
            card = card.on_click(move |_, cx| {
                let _ = weak.update(cx, |this, cx| this.toggle_plugin(&plugin_id, cx));
            });
        }

        card.child(
            div()
                .w_full()
                .flex_grow_1()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(8.0))
                                .child(icon_box)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(i18n.t(&plugin.name_key).into_owned()),
                                ),
                        )
                        .child(toggle),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_grow_1()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(i18n.t(&plugin.desc_key).into_owned()),
                )
                .child(tags_row),
        )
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

        // Language summary string
        let resolved_locale = self.state.resolved_locale();
        let lang_value = if self.state.locale.is_none() {
            i18n.t_args(
                "oobe.summary.language.follow",
                &[("locale", resolved_locale.native_name())],
            )
        } else {
            resolved_locale.native_name().to_string()
        };

        // Theme summary mode badge + full pair/theme name
        let dark_name = self
            .state
            .find_theme(&self.state.dark_theme_id)
            .map_or_else(|| self.state.dark_theme_id.clone(), |t| t.name.clone());
        let light_name = self
            .state
            .find_theme(&self.state.light_theme_id)
            .map_or_else(|| self.state.light_theme_id.clone(), |t| t.name.clone());
        let mode_badge_label = i18n.t(self.state.appearance_mode.label_key()).into_owned();
        let theme_value = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => format!("{dark_name} / {light_name}"),
            OobeAppearanceMode::Dark => dark_name,
            OobeAppearanceMode::Light => light_name,
        };

        let preview = self.state.preview_palette();
        let mut color_badges = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));

        for rgb in [
            preview.colors.accent,
            preview.ansi.red,
            preview.ansi.green,
            preview.ansi.yellow,
            preview.ansi.cyan,
            preview.ansi.magenta,
        ] {
            color_badges = color_badges.child(
                div()
                    .w(px(12.0))
                    .h(px(12.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(rgb, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(rgb, theme)),
            );
        }

        if self.state.use_system_accent {
            color_badges = color_badges.child(
                Badge::new(i18n.t("oobe.summary.theme.system_accent").into_owned(), ct)
                    .tone(Tone::Accent),
            );
        } else if self.state.accent_override.is_some() {
            color_badges = color_badges.child(
                Badge::new(i18n.t("oobe.summary.theme.custom_accent").into_owned(), ct)
                    .tone(Tone::Accent),
            );
        }
        if self.state.bg_override.is_some() {
            color_badges = color_badges.child(Badge::new(
                i18n.t("oobe.summary.theme.custom_bg").into_owned(),
                ct,
            ));
        }
        if self.state.cursor_color_override.is_some() {
            color_badges = color_badges.child(Badge::new(
                i18n.t("oobe.summary.theme.custom_cursor").into_owned(),
                ct,
            ));
        }
        if self.state.motion_plugin_enabled {
            let preset_name = i18n.t(oobe_motion_preset_label_key(
                self.state.effective_motion_preset(),
            ));
            let motion_badge =
                i18n.t_args("oobe.summary.motion.badge", &[("preset", &preset_name)]);
            color_badges = color_badges.child(Badge::new(motion_badge, ct).tone(Tone::Accent));
        }

        let edit_label = i18n.t("oobe.action.edit").into_owned();

        let make_edit_btn = |id: &'static str, step: OobeStep, cx: &mut Context<Self>| {
            let mut btn = Button::new(id, edit_label.clone(), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(policy);
            if ctx.interactive {
                let weak = cx.weak_entity();
                btn = btn.on_click(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| this.go_to_step(step, cx));
                });
            }
            btn
        };

        // Top 2-column summary cards (Language | Theme & Colors)
        let lang_card = div()
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_stretch()
            .child(
                Card::new(ct)
                    .padding(14.0)
                    .radius(12.0)
                    .fill_height(true)
                    .motion(policy)
                    .child(
                        div()
                            .w_full()
                            .flex_grow_1()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_row()
                                            .items_center()
                                            .gap(px(7.0))
                                            .child(render_icon(
                                                IconName::Sparkles,
                                                ICON_INLINE,
                                                theme.accent,
                                            ))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.text_muted)
                                                    .whitespace_nowrap()
                                                    .truncate()
                                                    .child(
                                                        i18n.t("oobe.summary.language.title")
                                                            .into_owned(),
                                                    ),
                                            ),
                                    )
                                    .child(make_edit_btn(
                                        "oobe-summary-edit-lang",
                                        OobeStep::Language,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(px(14.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(lang_value),
                            ),
                    ),
            );

        let theme_card = div()
            .w_full()
            .h_full()
            .min_w_0()
            .flex()
            .flex_row()
            .items_stretch()
            .child(
                Card::new(ct)
                    .padding(14.0)
                    .radius(12.0)
                    .fill_height(true)
                    .motion(policy)
                    .child(
                        div()
                            .w_full()
                            .flex_grow_1()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .flex_row()
                                            .flex_wrap()
                                            .items_center()
                                            .gap(px(7.0))
                                            .child(render_icon(
                                                IconName::Palette,
                                                ICON_INLINE,
                                                theme.accent,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.text_muted)
                                                    .whitespace_nowrap()
                                                    .child(
                                                        i18n.t("oobe.summary.theme.title")
                                                            .into_owned(),
                                                    ),
                                            )
                                            .child(
                                                Badge::new(mode_badge_label, ct).tone(Tone::Accent),
                                            ),
                                    )
                                    .child(make_edit_btn(
                                        "oobe-summary-edit-theme",
                                        OobeStep::ThemeAndColors,
                                        cx,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text)
                                    .child(theme_value),
                            )
                            .child(color_badges),
                    ),
            );

        // Plugins summary card
        let enabled_list: Vec<&OobePluginOption> = self
            .state
            .plugins
            .iter()
            .filter(|p| self.state.is_plugin_enabled(&p.id))
            .collect();
        let preset_key = self
            .state
            .active_preset()
            .map_or("oobe.plugins.preset.custom", OobePresetBundle::label_key);
        let preset_name = i18n.t(preset_key).into_owned();
        let en_s = enabled_list.len().to_string();
        let tot_s = self.state.plugins.len().to_string();
        let count_pill = i18n.t_args(
            "oobe.plugins.selected_count",
            &[("enabled", &en_s), ("total", &tot_s)],
        );

        let plugins_body = if enabled_list.is_empty() {
            div()
                .text_size(px(12.0))
                .text_color(theme.text_muted)
                .child(i18n.t("oobe.summary.plugins.none").into_owned())
                .into_any_element()
        } else {
            let mut chips = div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0));
            for plugin in enabled_list {
                chips = chips.child(
                    Badge::new(i18n.t(&plugin.name_key).into_owned(), ct)
                        .icon(plugin.icon())
                        .bordered(true)
                        .size(ControlSize::Sm),
                );
            }
            chips.into_any_element()
        };

        let plugins_card = Card::new(ct)
            .padding(14.0)
            .radius(12.0)
            .motion(policy)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(7.0))
                                    .child(render_icon(
                                        IconName::Sliders,
                                        ICON_INLINE,
                                        theme.accent,
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.text_muted)
                                            .whitespace_nowrap()
                                            .child(
                                                i18n.t("oobe.summary.plugins.title").into_owned(),
                                            ),
                                    )
                                    .child(Badge::new(preset_name, ct).tone(Tone::Accent))
                                    .child(Badge::new(count_pill, ct)),
                            )
                            .child(make_edit_btn(
                                "oobe-summary-edit-plugins",
                                OobeStep::Plugins,
                                cx,
                            )),
                    )
                    .child(plugins_body),
            );

        // Celebratory banner with animated GPU-scaled checkmark pop-in
        let accent_bg = theme.accent;
        let accent_fg = theme.accent_fg;
        let check_emblem = if ctx.allow_stagger && policy.should_animate_oobe_slide() {
            with_motion_value(
                ("oobe-ready-check-pop", ctx.epoch),
                div(),
                1.0,
                &policy,
                SpringPreset::Bouncy,
                MotionTokens::DEFAULT.normal,
                move |wrap, t| {
                    let scale = lerp_f32(0.55, 1.0, t.clamp(0.0, 1.12));
                    let alpha = t.clamp(0.0, 1.0);
                    wrap.w(px(44.0))
                        .h(px(44.0))
                        .rounded(px(12.0))
                        .flex_shrink_0()
                        .bg(accent_bg)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            Icon::new(IconName::Check, 22.0, accent_fg)
                                .scale(scale)
                                .alpha(alpha),
                        )
                },
            )
            .from(0.0)
            .channel(MotionChannel::Page)
            .into_any_element()
        } else {
            div()
                .w(px(44.0))
                .h(px(44.0))
                .rounded(px(12.0))
                .flex_shrink_0()
                .bg(accent_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(Icon::new(IconName::Check, 22.0, accent_fg))
                .into_any_element()
        };

        let ready_banner = Card::new(ct)
            .tone(Tone::Accent)
            .padding(16.0)
            .radius(12.0)
            .motion(policy)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(14.0))
                    .child(check_emblem)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(i18n.t("oobe.step.4.title").into_owned()),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(theme.text_muted)
                                    .child(i18n.t("oobe.step.4.subtitle").into_owned()),
                            ),
                    ),
            );

        let launch_hint = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .text_size(px(11.5))
            .text_color(theme.text_muted)
            .child(render_icon(IconName::Pawsh, ICON_SM, theme.accent))
            .child(i18n.t("oobe.summary.launch_hint").into_owned());

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.wrap_stagger(
                ctx.stagger_id("oobe-s4-banner", 0),
                0,
                8.0,
                ctx,
                div().w_full().child(ready_banner),
            ))
            .child(
                CardRow::new()
                    .gap(12.0)
                    .child(self.wrap_stagger(
                        ctx.stagger_id("oobe-s4-lang", 1),
                        1,
                        10.0,
                        ctx,
                        lang_card,
                    ))
                    .child(self.wrap_stagger(
                        ctx.stagger_id("oobe-s4-theme", 2),
                        2,
                        10.0,
                        ctx,
                        theme_card,
                    )),
            )
            .child(self.wrap_stagger(
                ctx.stagger_id("oobe-s4-plugins", 3),
                3,
                10.0,
                ctx,
                div().w_full().child(plugins_card),
            ))
            .child(self.wrap_stagger(ctx.stagger_id("oobe-s4-hint", 4), 4, 6.0, ctx, launch_hint))
            .into_any_element()
    }

    fn render_footer(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let ct = &theme.components;
        let policy = self.motion;
        let is_last = self.state.step.is_last();
        let is_exiting = self.exit_guard.is_exiting_or_done();

        // Left: Smoothly animated Back button presence (equal flex-1 slot keeps StepDots mathematically centered)
        let back_p = self.back_presence.clamped_value();
        let mut left_slot = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .justify_start();
        if self.back_presence.is_visible() {
            let back_interactive = !is_exiting && self.back_presence.target_open();
            let weak_back = cx.weak_entity();
            let mut back_btn = Button::new(
                "oobe-footer-back",
                i18n.t("oobe.action.back").into_owned(),
                ct,
            )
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
                (1.0 - back_p) * -10.0
            } else {
                0.0
            };
            left_slot = left_slot.child(PrepaintMotionElement::new(
                div().opacity(back_p).child(back_btn),
                point(px(dx), px(0.0)),
                false,
            ));
        }

        // Center: Spring-morphing StepDots (6px circle <-> 20px capsule)
        let weak_dots = cx.weak_entity();
        let dots = StepDots::new(
            "oobe-step-dots",
            OobeStep::ALL.len(),
            self.state.step.index(),
            ct,
        )
        .motion(policy)
        .on_select(move |idx, _, cx| {
            if let Some(step) = OobeStep::ALL.get(idx).copied() {
                let _ = weak_dots.update(cx, |this, cx| this.go_to_step(step, cx));
            }
        });

        // Right: Skip button + Primary Next / Launch Pawsh CTA with mode crossfade & Step 4 halo
        let primary_label = if is_last {
            i18n.t("oobe.action.launch").into_owned()
        } else {
            i18n.t("oobe.action.next").into_owned()
        };
        let primary_icon = if is_last {
            IconName::Pawsh
        } else {
            IconName::ChevronRight
        };

        let weak_skip = cx.weak_entity();
        let skip_btn = Button::new(
            "oobe-footer-skip",
            i18n.t("oobe.action.skip").into_owned(),
            ct,
        )
        .variant(ButtonVariant::Ghost)
        .size(ControlSize::Md)
        .disabled(is_exiting)
        .motion(policy)
        .on_click(move |window, cx| {
            let _ = weak_skip.update(cx, |this, cx| this.finish(true, window, cx));
        });

        let weak_primary = cx.weak_entity();
        let primary_btn = Button::new("oobe-footer-primary", primary_label, ct)
            .variant(ButtonVariant::Primary)
            .size(ControlSize::Md)
            .trailing_icon(primary_icon)
            .disabled(is_exiting)
            .motion(policy)
            .on_click(move |window, cx| {
                let _ = weak_primary.update(cx, |this, cx| this.go_next_or_finish(window, cx));
            });

        let primary_wrapped = policy.wrap_fade_in(
            ("oobe-primary-cta-mode", usize::from(is_last)),
            policy.fast_duration,
            policy.effective_reduced_motion(),
            div()
                .rounded(px(ControlSize::Md.radius_px()))
                .when(is_last && policy.allows_animated_shadows(), |d| {
                    d.shadow(ct.focus_halo_shadow(0.95))
                })
                .child(primary_btn),
        );

        let mut right_slot = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .items_center()
            .justify_end()
            .gap(px(10.0));
        if !is_last {
            right_slot = right_slot.child(skip_btn);
        }
        right_slot = right_slot.child(primary_wrapped);

        div()
            .w_full()
            .h(px(58.0))
            .flex_shrink_0()
            .px(px(24.0))
            .bg(theme.surface)
            .border_t_1()
            .border_color(theme.divider_hairline)
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .child(left_slot)
            .child(div().flex_shrink_0().child(dots))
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
        let policy = self.motion;
        let i18n = global_i18n().snapshot();
        let glass = GlassTokens::from_theme(&self.theme);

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

        let titlebar = self.render_titlebar(&i18n, &glass, cx);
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
                self.render_step_body(out_step, out_ctx, preview_colors, &i18n, window, cx);
            let out_layer = div()
                .id(("oobe-step-outgoing", out_step.index()))
                .absolute()
                .inset_0()
                .overflow_hidden()
                .opacity(out_alpha)
                .child(
                    div()
                        .w_full()
                        .max_w(px(800.0))
                        .mx_auto()
                        .px(px(28.0))
                        .py(px(20.0))
                        .child(out_content),
                );
            step_stage = step_stage.child(PrepaintMotionElement::new(
                out_layer,
                point(px(out_dx), px(0.0)),
                true,
            ));
        }

        // Active (incoming) step layer: unique step+epoch scroll ID avoids scroll-offset leaks.
        let in_ctx = StepRenderCtx {
            interactive: !self.exit_guard.is_exiting_or_done(),
            allow_stagger: true,
            epoch,
        };
        let step_content =
            self.render_step_body(self.state.step, in_ctx, preview_colors, &i18n, window, cx);
        let scroll_key = (epoch << 3) | (self.state.step.index() as u64);
        let scroll_body = div()
            .id(ElementId::from(("oobe-step-scroll", scroll_key)))
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .opacity(in_alpha)
            .child(
                div()
                    .w_full()
                    .max_w(px(800.0))
                    .mx_auto()
                    .px(px(28.0))
                    .py(px(20.0))
                    .child(step_content),
            )
            .smooth_scroll();

        step_stage = step_stage.child(PrepaintMotionElement::new(
            scroll_body,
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

/// Computes a contrast-aware border ring for circular color swatches so white swatches stay
/// crisp on Light surfaces and near-black swatches stay crisp on Dark surfaces.
fn swatch_dot_border(swatch_rgb: RgbColor, theme: &ResolvedTheme) -> Hsla {
    let lum = relative_luminance(swatch_rgb);
    if theme.palette.is_light {
        let alpha = if lum > 0.65 { 0.34 } else { 0.16 };
        rgb_to_hsla(RgbColor::new(15, 23, 42), alpha)
    } else {
        let alpha = if lum < 0.08 { 0.30 } else { 0.16 };
        rgb_to_hsla(RgbColor::WHITE, alpha)
    }
}

fn labeled_customization_row(
    label: String,
    controls: AnyElement,
    theme: &ResolvedTheme,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(controls)
        .into_any_element()
}

fn preview_mono_font(window: &Window) -> Font {
    let chain = default_font_fallbacks();
    let plan = resolve_window_font_plan(&chain, window.text_system());
    font_from_plan(&plan, false, false)
}

fn render_mini_terminal_box(
    palette: &ThemePalette,
    colors: MiniTerminalColors,
    blink_style: CursorBlinkStyle,
    cursor_opacity: f32,
    i18n: &I18nSnapshot,
    window: &Window,
) -> AnyElement {
    let a = &palette.ansi;
    let mono = preview_mono_font(window);

    let blink_key = match blink_style {
        CursorBlinkStyle::Solid => "oobe.theme.blink.solid",
        CursorBlinkStyle::StepBlink => "oobe.theme.blink.step_blink",
        CursorBlinkStyle::SmoothFade => "oobe.theme.blink.smooth_fade",
        CursorBlinkStyle::Pulse => "oobe.theme.blink.pulse",
    };

    div()
        .w_full()
        .rounded(px(10.0))
        .overflow_hidden()
        .border_1()
        .border_color(colors.border.alpha(0.80))
        .bg(colors.term_bg)
        .flex()
        .flex_col()
        // Mini terminal chrome bar
        .child(
            div()
                .w_full()
                .h(px(28.0))
                .px(px(10.0))
                .bg(colors.surface)
                .border_b_1()
                .border_color(colors.border.alpha(0.55))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(4.5))
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(a.red, 0.90)),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(a.yellow, 0.90)),
                                )
                                .child(
                                    div()
                                        .w(px(8.0))
                                        .h(px(8.0))
                                        .rounded_full()
                                        .bg(rgb_to_hsla(a.green, 0.90)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.text_muted)
                                .truncate()
                                .child(i18n.t("oobe.theme.terminal_preview.tab").into_owned()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .flex_shrink_0()
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(colors.accent.alpha(0.16))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(colors.accent)
                                .whitespace_nowrap()
                                .child(palette.name.clone()),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(colors.term_fg.alpha(0.10))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(colors.text_muted)
                                .whitespace_nowrap()
                                .child(i18n.t(blink_key).into_owned()),
                        ),
                ),
        )
        // Mini terminal canvas lines
        .child(
            div()
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .font(mono)
                .text_size(px(12.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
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
                                .child("pawsh status --plugins"),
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
                        .gap(px(8.0))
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
                                .text_color(colors.term_fg.alpha(0.92))
                                .truncate()
                                .child(i18n.t("oobe.theme.terminal_preview.status").into_owned()),
                        )
                        .child(
                            div()
                                .text_color(rgb_to_hsla(a.yellow, 1.0))
                                .whitespace_nowrap()
                                .child("0.4ms"),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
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
                                .w(px(7.5))
                                .h(px(14.0))
                                .rounded(px(2.0))
                                .flex_shrink_0()
                                .bg(colors.cursor.alpha(cursor_opacity)),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::contrast_ratio;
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

    #[gpui::test]
    fn oobe_window_view_renders_all_steps_transitions_motion_presets_and_exit_handoff(
        cx: &mut gpui::TestAppContext,
    ) {
        use crate::oobe::state::{default_theme_options, full_catalog_plugin_options};
        use pawsh_ui::motion::MotionSettings;
        use std::cell::RefCell;
        use std::rc::Rc;

        let finished_results: Rc<RefCell<Vec<OobeResult>>> = Rc::new(RefCell::new(Vec::new()));
        let results_sink = Rc::clone(&finished_results);

        let launch = OobeLaunchConfig {
            initial_locale: Some(Locale::En),
            system_tone: ThemeTone::Dark,
            system_accent: Some(RgbColor::from_u32(0x38BDF8)),
            initial_use_system_accent: false,
            themes: default_theme_options(),
            plugins: Some(full_catalog_plugin_options()),
            initial_cursor_blink_style: CursorBlinkStyle::Solid,
            initial_motion_settings: MotionSettings::from_preset(MotionPreset::Balanced),
            motion_plugin_enabled: true,
            core_reduce_motion: None,
            os_reduce_motion: false,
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
}
