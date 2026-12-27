//! Dedicated 4-step GPUI 0.3 Out-of-Box Experience (OOBE) first-run setup window
//! (`880 × 620`, calm custom drag titlebar, single quiet top step indicator, live locale &
//! side-by-side theme preview, directional zero-reflow step transitions, and low-end PC presets).

mod appearance;
mod chrome;
mod plugins_step;
mod preview;
mod summary;
mod welcome;

#[cfg(test)]
mod tests;

use crate::oobe::i18n::{OobeKey, ensure_oobe_i18n_registered};
use crate::oobe::state::{
    OobeAppearanceMode, OobeExitGuard, OobeLaunchConfig, OobePresetBundle, OobeResult, OobeState,
    OobeStep, oobe_exit_duration,
};
use crate::workspace_hub::AppSharedContext;
use gpui_kit::{
    AnyElement, App, AppContext, Bounds, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Pixels, Render, Styled,
    Subscription, Task, TitlebarOptions, Window, WindowBackgroundAppearance, WindowOptions, canvas,
    div, point, px, size,
};
use pawsh_core::{BackdropMode, CursorBlinkStyle, Locale, RgbColor, ThemeTone, global_i18n};
#[cfg(not(test))]
use pawsh_ui::motion::detect_os_reduce_motion;
use pawsh_ui::motion::{
    EasingCurve, MotionPolicy, MotionPreset, PageTransitionController, PrepaintMotionElement,
    PresenceController, SpringPreset, TransitionDirection,
};
#[cfg(not(test))]
use pawsh_ui::spawn_system_accent_watcher;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::window_chrome::{
    appearance_tone, pawsh_window_options, render_client_resize_handles,
};
use pawsh_ui::{I18nUiExt, SystemAccentWatcher, UiScale, WhenExt, detect_system_accent};
use preview::{MiniTerminalColors, PreviewPaletteBlend};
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

pub(super) const OOBE_TITLEBAR_HEIGHT: f32 = 40.0;
pub(super) const OOBE_STEP_SLIDE_PX: f32 = 32.0;
pub(super) const OOBE_EXIT_LIFT_PX: f32 = 10.0;
pub(super) const PREVIEW_BLEND_BASE_MS: u64 = 180;

/// Shared map recording laid-out element bounds during headless GPUI layout audits.
pub type OobeBoundsProbeMap = Rc<RefCell<HashMap<&'static str, Bounds<Pixels>>>>;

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
pub(super) fn schedule_oobe_wake(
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
pub(super) struct StepRenderCtx {
    pub(super) interactive: bool,
    pub(super) allow_stagger: bool,
    pub(super) epoch: u64,
}

impl StepRenderCtx {
    #[inline]
    pub(super) const fn stagger_id(self, prefix: &'static str, slot: u64) -> (&'static str, u64) {
        (prefix, (self.epoch << 4) | (slot & 0x0F))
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
