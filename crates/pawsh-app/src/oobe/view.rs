//! Dedicated 4-step GPUI 0.3 Out-of-Box Experience (OOBE) first-run setup window
//! (`880 × 620`, custom drag titlebar, responsive & scrollable, live locale & theme preview).

use crate::oobe::i18n::ensure_oobe_i18n_registered;
use crate::oobe::state::{
    OOBE_ACCENT_SWATCHES, OOBE_BG_PRESETS, OOBE_CURSOR_PRESETS, OobeAppearanceMode,
    OobeLaunchConfig, OobePluginCategory, OobePluginOption, OobePresetBundle, OobeResult,
    OobeState, OobeStep, OobeThemeOption, dependency_label_key,
};
use crate::terminal_pane::font_plan::{build_effective_font_plan, font_from_plan};
use crate::workspace_hub::AppSharedContext;
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, ElementId, FocusHandle, Focusable, Font,
    FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render,
    SharedString, StatefulInteractiveElement, Styled, Subscription, Task, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowControlArea, WindowHandle, WindowOptions, div, point, px,
    rgba, size,
};
use pawsh_config::default_font_fallbacks;
use pawsh_core::{
    CursorBlinkStyle, I18nSnapshot, Locale, RgbColor, ThemePalette, ThemeTone, global_i18n,
    relative_luminance,
};
use pawsh_ui::icons::{ICON_INLINE, ICON_SECTION, ICON_SM, ICON_TOOLBAR, IconName, render_icon};
use pawsh_ui::theme_runtime::{GlassTokens, ResolvedTheme, accent_foreground_rgb, rgb_to_hsla};
use pawsh_ui::widgets::{WhenExt, thumb_shadow};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
use pawsh_ui::window_chrome::{
    appearance_tone, handle_titlebar_drag_mouse_down, pawsh_window_options,
    render_client_resize_handles,
};
use pawsh_ui::{SystemAccentWatcher, detect_system_accent, spawn_system_accent_watcher};
use std::sync::Arc;
use std::time::Instant;

/// Default width of the dedicated OOBE setup window (logical pixels).
pub const OOBE_WINDOW_WIDTH: f32 = 880.0;

/// Default height of the dedicated OOBE setup window (logical pixels).
pub const OOBE_WINDOW_HEIGHT: f32 = 620.0;

/// Minimum resizable width of the OOBE setup window (logical pixels).
pub const OOBE_MIN_WIDTH: f32 = 720.0;

/// Minimum resizable height of the OOBE setup window (logical pixels).
pub const OOBE_MIN_HEIGHT: f32 = 520.0;

const OOBE_TITLEBAR_HEIGHT: f32 = 42.0;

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

/// GPUI 0.3 root view for the 4-step Pawsh OOBE First-Run Setup Window.
pub struct OobeWindowView {
    state: OobeState,
    theme: Arc<ResolvedTheme>,
    on_finish: Option<OobeFinishCallback>,
    focus_handle: FocusHandle,
    cursor_phase_start: Instant,
    preview_blink_task: Option<Task<()>>,
    _appearance_sub: Subscription,
    _system_accent_task: Task<()>,
    _system_accent_watcher: Option<SystemAccentWatcher>,
}

impl OobeWindowView {
    /// Creates a new [`OobeWindowView`], syncing live OS appearance and i18n bundles immediately.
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
        let state = OobeState::new(launch);
        let theme = state.resolve_preview_theme();

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let appearance_sub = cx.observe_window_appearance(window, |this, window, cx| {
            let next_tone = appearance_tone(window.appearance());
            let next_accent = detect_system_accent();
            let mut changed = false;
            if this.state.system_tone != next_tone {
                this.state.set_system_tone(next_tone);
                changed = true;
            }
            if this.state.system_accent != next_accent {
                this.state.set_system_accent(next_accent);
                changed = true;
            }
            if changed {
                this.refresh_theme();
                cx.notify();
            }
        });

        let (accent_tx, mut accent_rx) = tokio::sync::mpsc::unbounded_channel::<Option<RgbColor>>();
        let system_accent_watcher = Some(spawn_system_accent_watcher(move |next_accent| {
            let _ = accent_tx.send(next_accent);
        }));
        let system_accent_task = cx.spawn(async move |this, cx| {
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
                            view.refresh_theme();
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !still_alive {
                    break;
                }
            }
        });

        let mut view = Self {
            state,
            theme,
            on_finish: Some(on_finish),
            focus_handle,
            cursor_phase_start: Instant::now(),
            preview_blink_task: None,
            _appearance_sub: appearance_sub,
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

    fn refresh_theme(&mut self) {
        self.theme = self.state.resolve_preview_theme();
    }

    fn set_locale(&mut self, locale: Option<Locale>, window: &mut Window, cx: &mut Context<Self>) {
        self.state.set_locale(locale);
        window.set_window_title(&global_i18n().t("oobe.window.title"));
        if cx.has_global::<AppSharedContext>() {
            cx.global_mut::<AppSharedContext>().bump_locale_revision();
        }
        cx.notify();
    }

    fn set_appearance_mode(&mut self, mode: OobeAppearanceMode, cx: &mut Context<Self>) {
        self.state.set_appearance_mode(mode);
        self.refresh_theme();
        cx.notify();
    }

    fn set_follow_preview_tone(&mut self, tone: ThemeTone, cx: &mut Context<Self>) {
        self.state.set_follow_preview_tone(tone);
        self.refresh_theme();
        cx.notify();
    }

    fn select_theme(&mut self, theme_id: &str, cx: &mut Context<Self>) {
        if self.state.select_theme(theme_id) {
            self.refresh_theme();
            cx.notify();
        }
    }

    fn set_use_system_accent(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.state.set_use_system_accent(enabled);
        self.refresh_theme();
        cx.notify();
    }

    fn set_accent_override(&mut self, color: Option<RgbColor>, cx: &mut Context<Self>) {
        self.state.set_accent_override(color);
        self.refresh_theme();
        cx.notify();
    }

    fn set_bg_override(&mut self, color: Option<RgbColor>, cx: &mut Context<Self>) {
        self.state.bg_override = color;
        self.refresh_theme();
        cx.notify();
    }

    fn set_cursor_override(&mut self, color: Option<RgbColor>, cx: &mut Context<Self>) {
        self.state.cursor_color_override = color;
        self.refresh_theme();
        cx.notify();
    }

    fn set_cursor_blink_style(&mut self, style: CursorBlinkStyle, cx: &mut Context<Self>) {
        self.state.cursor_blink_style = style;
        self.cursor_phase_start = Instant::now();
        self.sync_preview_blink_timer(cx);
        cx.notify();
    }

    /// Drives the live mini-terminal cursor preview animation while on Step 2.
    ///
    /// Schedules zero background timers on other steps, for [`CursorBlinkStyle::Solid`],
    /// or when OS `reduce_motion` is enabled.
    fn sync_preview_blink_timer(&mut self, cx: &mut Context<Self>) {
        if self.state.step != OobeStep::ThemeAndColors || cx.reduce_motion() {
            self.preview_blink_task = None;
            return;
        }
        let Some(interval) = self
            .state
            .cursor_blink_style
            .tick_interval(CursorBlinkStyle::DEFAULT_PERIOD_MS)
        else {
            self.preview_blink_task = None;
            return;
        };

        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(interval).await;
                let keep_going = this
                    .update(cx, |view, cx| {
                        if view.state.step != OobeStep::ThemeAndColors
                            || !view.state.cursor_blink_style.is_blinking()
                            || cx.reduce_motion()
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
        self.state.apply_preset(preset);
        cx.notify();
    }

    fn enable_all_plugins(&mut self, cx: &mut Context<Self>) {
        self.state.enable_all_plugins();
        cx.notify();
    }

    fn toggle_plugin(&mut self, plugin_id: &str, cx: &mut Context<Self>) {
        if self.state.toggle_plugin(plugin_id).is_some() {
            cx.notify();
        }
    }

    fn go_next_or_finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.step.is_last() {
            self.finish(false, window, cx);
        } else if self.state.next_step() {
            if self.state.step == OobeStep::ThemeAndColors {
                self.cursor_phase_start = Instant::now();
            }
            self.sync_preview_blink_timer(cx);
            cx.notify();
        }
    }

    fn go_prev(&mut self, cx: &mut Context<Self>) {
        if self.state.prev_step() {
            if self.state.step == OobeStep::ThemeAndColors {
                self.cursor_phase_start = Instant::now();
            }
            self.sync_preview_blink_timer(cx);
            cx.notify();
        }
    }

    fn go_to_step(&mut self, step: OobeStep, cx: &mut Context<Self>) {
        if self.state.step != step {
            self.state.go_to_step(step);
            if self.state.step == OobeStep::ThemeAndColors {
                self.cursor_phase_start = Instant::now();
            }
            self.sync_preview_blink_timer(cx);
            cx.notify();
        }
    }

    fn finish(&mut self, skipped: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut cb) = self.on_finish.take() else {
            return;
        };
        let result = self.state.build_result(skipped);
        cb(result, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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

    fn render_titlebar(
        &self,
        i18n: &I18nSnapshot,
        glass: &GlassTokens,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let hover_bg = glass.control_hover_bg;
        let text_color = theme.text;
        let muted = theme.text_muted;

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
                .pl(px(if cfg!(target_os = "macos") { 6.0 } else { 14.0 }))
                .pr(px(10.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .flex_shrink_0()
                .window_control_area(WindowControlArea::Drag)
                .child(render_icon(IconName::Pawsh, ICON_TOOLBAR, theme.accent))
                .child(
                    div()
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
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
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

        // Right-side Skip Setup pill button
        bar = bar.child(
            div()
                .id("oobe-header-skip")
                .h(px(26.0))
                .px(px(10.0))
                .mr(px(if cfg!(target_os = "macos") { 12.0 } else { 8.0 }))
                .rounded(px(6.0))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(muted)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg).text_color(text_color))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| {
                    this.finish(true, window, cx);
                }))
                .child(i18n.t("oobe.action.skip_setup").into_owned()),
        );

        // Non-macOS Window Close button
        #[cfg(not(target_os = "macos"))]
        {
            let close_hover_bg: gpui::Hsla = if cfg!(target_os = "windows") {
                rgba(0xE81123FF).into()
            } else {
                rgb_to_hsla(theme.palette.colors.danger, 0.88)
            };
            let close_hover_fg = rgb_to_hsla(RgbColor::WHITE, 0.98);
            let ctrl_w = if cfg!(target_os = "windows") {
                px(46.0)
            } else {
                px(30.0)
            };
            let close_btn = div()
                .id("oobe-win-close")
                .group("oobe-win-close-grp")
                .w(ctrl_w)
                .h(if cfg!(target_os = "windows") {
                    px(OOBE_TITLEBAR_HEIGHT)
                } else {
                    px(28.0)
                })
                .when(!cfg!(target_os = "windows"), |d| {
                    d.mr(px(8.0)).rounded(px(6.0))
                })
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .window_control_area(WindowControlArea::Close)
                .hover(move |s| s.bg(close_hover_bg))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, window, _| window.remove_window())
                .child(
                    render_icon(IconName::Close, ICON_SM, theme.text_muted)
                        .group_hover("oobe-win-close-grp", move |s| s.text_color(close_hover_fg)),
                );
            bar = bar.child(close_btn);
        }

        bar.into_any_element()
    }

    fn render_stepper(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let active_idx = self.state.step.index();
        let accent_fg = theme.accent_fg;
        let hover_bg = theme.control_hover_bg;

        let mut row = div()
            .w_full()
            .max_w(px(760.0))
            .mx_auto()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(6.0));

        for (idx, step) in OobeStep::ALL.into_iter().enumerate() {
            let is_current = idx == active_idx;
            let is_done = idx < active_idx;

            let circle_bg = if is_current || is_done {
                theme.accent
            } else {
                theme.control_active_bg
            };
            let circle_fg = if is_current || is_done {
                accent_fg
            } else {
                theme.text_muted
            };
            let label_color = if is_current {
                theme.text
            } else if is_done {
                theme.accent
            } else {
                theme.text_muted
            };

            let badge = div()
                .w(px(22.0))
                .h(px(22.0))
                .rounded_full()
                .flex_shrink_0()
                .bg(circle_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(if is_done {
                    render_icon(IconName::Check, 12.0, circle_fg).into_any_element()
                } else {
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(circle_fg)
                        .child(step.number().to_string())
                        .into_any_element()
                });

            let step_btn = div()
                .id(ElementId::from(("oobe-step-pill", idx)))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(8.0))
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(7.0))
                .bg(if is_current {
                    theme.accent_subtle_bg
                } else {
                    rgba(0x00000000).into()
                })
                .cursor_pointer()
                .hover(move |s| if is_current { s } else { s.bg(hover_bg) })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.go_to_step(step, cx);
                }))
                .child(badge)
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(if is_current {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(label_color)
                        .whitespace_nowrap()
                        .child(i18n.t(step.short_label_key()).into_owned()),
                );

            row = row.child(step_btn);

            if idx + 1 < OobeStep::ALL.len() {
                let connector_color = if is_done {
                    rgb_to_hsla(theme.palette.colors.accent, 0.55)
                } else {
                    theme.divider_hairline
                };
                row = row.child(
                    div()
                        .flex_1()
                        .min_w(px(12.0))
                        .h(px(1.5))
                        .rounded_full()
                        .bg(connector_color),
                );
            }
        }

        div()
            .w_full()
            .flex_shrink_0()
            .overflow_hidden()
            .px(px(24.0))
            .py(px(11.0))
            .bg(theme.surface)
            .border_b_1()
            .border_color(theme.divider_hairline)
            .child(row)
            .into_any_element()
    }

    fn render_step_heading(&self, i18n: &I18nSnapshot) -> AnyElement {
        let theme = self.theme.as_ref();
        let step = self.state.step;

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

    fn render_step_language(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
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

        let mut cards_row = div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .gap(px(14.0));

        let active_badge_text = i18n.t("oobe.lang.selected_badge").into_owned();
        let hover_bg = theme.control_hover_bg;

        for (choice, slug, title, desc, preview, icon) in cards {
            let selected = self.state.locale == choice;
            let card_bg = if selected {
                theme.accent_subtle_bg
            } else {
                theme.control_bg
            };
            let card_border = if selected {
                theme.accent
            } else {
                theme.subtle_border
            };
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
                .rounded(px(10.0))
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
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded_full()
                        .flex_shrink_0()
                        .bg(theme.accent)
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .child(render_icon(IconName::Check, 11.0, theme.accent_fg))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.accent_fg)
                                .whitespace_nowrap()
                                .child(active_badge_text.clone()),
                        ),
                );
            }

            let card = div()
                .id(format!("oobe-lang-card-{slug}"))
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .p(px(16.0))
                .rounded(px(12.0))
                .bg(card_bg)
                .border_1()
                .border_color(card_border)
                .flex()
                .flex_col()
                .justify_between()
                .gap(px(14.0))
                .cursor_pointer()
                .hover(move |s| if selected { s } else { s.bg(hover_bg) })
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.set_locale(choice, window, cx);
                }))
                .child(top_row)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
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
                        .rounded(px(6.0))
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
                        .truncate()
                        .child(preview),
                );

            cards_row = cards_row.child(card);
        }

        // Welcome hero emblem strip
        let hero_banner = div()
            .w_full()
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.subtle_border)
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
                    .child(render_icon(IconName::Pawsh, 24.0, theme.accent)),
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
            );

        let keyboard_tip = div()
            .w_full()
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(render_icon(IconName::Command, ICON_SM, theme.accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(11.5))
                    .text_color(theme.text_muted)
                    .child(i18n.t("oobe.lang.live_hint").into_owned()),
            );

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(hero_banner)
            .child(cards_row)
            .child(keyboard_tip)
            .into_any_element()
    }

    fn render_step_theme_and_colors(
        &self,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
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

        // 1. Appearance Mode segmented selector
        let mut mode_track = div()
            .p(px(3.0))
            .rounded(px(9.0))
            .bg(theme.control_bg)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.0));

        let hover_bg = theme.control_hover_bg;
        for mode in OobeAppearanceMode::ALL {
            let active = self.state.appearance_mode == mode;
            mode_track = mode_track.child(
                div()
                    .id(format!("oobe-mode-{}", mode.slug()))
                    .h(px(28.0))
                    .px(px(12.0))
                    .rounded(px(6.0))
                    .flex_shrink_0()
                    .bg(if active {
                        theme.accent
                    } else {
                        rgba(0x00000000).into()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme.accent_fg
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| if active { s } else { s.bg(hover_bg) })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_appearance_mode(mode, cx);
                    }))
                    .child(i18n.t(mode.label_key()).into_owned()),
            );
        }

        let mode_bar = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .child(mode_track)
            .child(
                div()
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(theme.accent_subtle_bg)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.accent)
                    .whitespace_nowrap()
                    .child(preview_badge),
            );

        // 2. Follow-System paired Light/Dark quick-preview strip
        let follow_pair_strip = if self.state.appearance_mode == OobeAppearanceMode::FollowSystem {
            let dark_name = self
                .state
                .find_theme(&self.state.dark_theme_id)
                .map_or_else(|| self.state.dark_theme_id.clone(), |t| t.name.clone());
            let light_name = self
                .state
                .find_theme(&self.state.light_theme_id)
                .map_or_else(|| self.state.light_theme_id.clone(), |t| t.name.clone());
            let previewing_dark = preview_tone == ThemeTone::Dark;

            Some(
                div()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .rounded(px(9.0))
                    .bg(theme.surface)
                    .border_1()
                    .border_color(theme.subtle_border)
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .truncate()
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
                                cx,
                            )),
                    ),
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
            let mut row = div()
                .w_full()
                .flex()
                .flex_row()
                .items_stretch()
                .gap(px(8.0));
            for (col_idx, opt) in chunk.iter().enumerate() {
                row = row.child(self.render_theme_card(row_idx * cols + col_idx, opt, i18n, cx));
            }
            for _ in chunk.len()..cols {
                row = row.child(div().flex_1().min_w_0());
            }
            grid = grid.child(row);
        }

        // 4. Color Customization Strip (Accents + Terminal BG + Cursor Color + Cursor Blink)
        let customization = self.render_color_customization_strip(i18n, cx);

        // 5. Live Mini Terminal Preview Box
        let terminal_preview = self.render_live_terminal_preview(i18n, cx);

        let mut body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_step_heading(i18n))
            .child(mode_bar);

        if let Some(strip) = follow_pair_strip {
            body = body.child(strip);
        }

        body.child(grid)
            .child(customization)
            .child(terminal_preview)
            .into_any_element()
    }

    fn render_pair_preview_pill(
        &self,
        id: &'static str,
        label: String,
        active: bool,
        tone: ThemeTone,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let hover_bg = theme.control_hover_bg;
        div()
            .id(id)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .flex_shrink_0()
            .bg(if active {
                theme.accent_subtle_bg
            } else {
                theme.control_bg
            })
            .border_1()
            .border_color(if active {
                theme.accent
            } else {
                theme.subtle_border
            })
            .text_size(px(10.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active {
                theme.accent
            } else {
                theme.text_muted
            })
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |s| if active { s } else { s.bg(hover_bg) })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_follow_preview_tone(tone, cx);
            }))
            .child(label)
            .into_any_element()
    }

    fn render_theme_card(
        &self,
        card_idx: usize,
        opt: &OobeThemeOption,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let is_dark_pair = opt.tone == ThemeTone::Dark && self.state.dark_theme_id == opt.id;
        let is_light_pair = opt.tone == ThemeTone::Light && self.state.light_theme_id == opt.id;
        let is_previewed = self.state.preview_theme_id() == opt.id;
        let is_selected = match self.state.appearance_mode {
            OobeAppearanceMode::FollowSystem => is_dark_pair || is_light_pair,
            OobeAppearanceMode::Dark => is_dark_pair,
            OobeAppearanceMode::Light => is_light_pair,
        };

        let card_bg = if is_previewed {
            theme.accent_subtle_bg
        } else if is_selected {
            theme.control_active_bg
        } else {
            theme.control_bg
        };
        let card_border = if is_previewed {
            theme.accent
        } else if is_selected {
            rgb_to_hsla(theme.palette.colors.accent, 0.55)
        } else {
            theme.subtle_border
        };
        let hover_bg = theme.control_hover_bg;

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

        let target_id = opt.id.clone();

        div()
            .id(ElementId::from(("oobe-theme-card", card_idx)))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .cursor_pointer()
            .hover(move |s| if is_previewed { s } else { s.bg(hover_bg) })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_theme(&target_id, cx);
            }))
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
                            .truncate()
                            .child(opt.name.clone()),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.5))
                            .rounded(px(4.0))
                            .flex_shrink_0()
                            .bg(if is_selected {
                                theme.accent
                            } else {
                                theme.pill_bg
                            })
                            .text_size(px(9.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_selected {
                                theme.accent_fg
                            } else {
                                theme.text_muted
                            })
                            .whitespace_nowrap()
                            .child(badge_text),
                    ),
            )
            .child(preview_strip)
            .into_any_element()
    }

    fn render_color_customization_strip(
        &self,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let hover_bg = theme.control_hover_bg;

        // Accent color swatches: "System Accent" (when OS accent detected or already enabled)
        // right beside "Theme Default" + curated manual swatches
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
            accent_row = accent_row.child(self.render_swatch_pill(
                "oobe-accent-system".to_string(),
                label,
                sys_rgb,
                active,
                cx.listener(|this, _, _, cx| {
                    this.set_use_system_accent(true, cx);
                }),
            ));
        } else if self.state.use_system_accent {
            let fallback_rgb = self.state.active_base_palette().colors.accent;
            accent_row = accent_row.child(self.render_swatch_pill(
                "oobe-accent-system".to_string(),
                i18n.t("oobe.theme.accent.system").into_owned(),
                fallback_rgb,
                true,
                cx.listener(|this, _, _, cx| {
                    this.set_use_system_accent(true, cx);
                }),
            ));
        }
        for swatch in OOBE_ACCENT_SWATCHES {
            let active =
                !self.state.use_system_accent && self.state.accent_override == swatch.color;
            let dot_rgb = swatch
                .color
                .unwrap_or_else(|| self.state.active_base_palette().colors.accent);
            accent_row = accent_row.child(self.render_swatch_pill(
                format!("oobe-accent-{}", swatch.slug),
                i18n.t(swatch.label_key).into_owned(),
                dot_rgb,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_accent_override(swatch.color, cx);
                }),
            ));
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
            bg_row = bg_row.child(self.render_swatch_pill(
                format!("oobe-bg-{}", swatch.slug),
                i18n.t(swatch.label_key).into_owned(),
                dot_rgb,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_bg_override(swatch.color, cx);
                }),
            ));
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
            cursor_row = cursor_row.child(self.render_swatch_pill(
                format!("oobe-cursor-{}", swatch.slug),
                i18n.t(swatch.label_key).into_owned(),
                dot_rgb,
                active,
                cx.listener(move |this, _, _, cx| {
                    this.set_cursor_override(swatch.color, cx);
                }),
            ));
        }
        // Match Accent pill (only highlight if it's not identical to one of the fixed swatches)
        let match_accent_active = self.state.cursor_color_override == Some(effective_accent)
            && !OOBE_CURSOR_PRESETS
                .iter()
                .any(|s| s.color == Some(effective_accent));
        cursor_row = cursor_row.child(self.render_swatch_pill(
            "oobe-cursor-match-accent".to_string(),
            i18n.t("oobe.theme.cursor.accent").into_owned(),
            effective_accent,
            match_accent_active,
            cx.listener(move |this, _, _, cx| {
                let accent = this.state.preview_palette().colors.accent;
                this.set_cursor_override(Some(accent), cx);
            }),
        ));

        // Cursor blink animation pills
        let mut blink_row = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0));
        for style in CursorBlinkStyle::ALL {
            let active = self.state.cursor_blink_style == style;
            let key = match style {
                CursorBlinkStyle::Solid => "oobe.theme.blink.solid",
                CursorBlinkStyle::StepBlink => "oobe.theme.blink.step_blink",
                CursorBlinkStyle::SmoothFade => "oobe.theme.blink.smooth_fade",
                CursorBlinkStyle::Pulse => "oobe.theme.blink.pulse",
            };
            blink_row = blink_row.child(
                div()
                    .id(format!("oobe-blink-{}", style.label()))
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .flex_shrink_0()
                    .bg(if active {
                        theme.accent_subtle_bg
                    } else {
                        theme.control_bg
                    })
                    .border_1()
                    .border_color(if active {
                        theme.accent
                    } else {
                        theme.subtle_border
                    })
                    .text_size(px(11.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        theme.accent
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| if active { s } else { s.bg(hover_bg) })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_cursor_blink_style(style, cx);
                    }))
                    .child(i18n.t(key).into_owned()),
            );
        }

        div()
            .w_full()
            .p(px(12.0))
            .rounded(px(10.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.subtle_border)
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_muted)
                    .child(i18n.t("oobe.theme.customize.section").into_owned()),
            )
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
                blink_row.into_any_element(),
                theme,
            ))
            .into_any_element()
    }

    fn render_swatch_pill(
        &self,
        id: String,
        label: String,
        swatch_rgb: RgbColor,
        active: bool,
        on_click: impl Fn(&gpui::ClickEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let hover_bg = theme.control_hover_bg;
        let check_fg = rgb_to_hsla(accent_foreground_rgb(swatch_rgb), 1.0);

        div()
            .id(SharedString::from(id))
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(7.0))
            .flex_shrink_0()
            .bg(if active {
                theme.accent_subtle_bg
            } else {
                theme.control_bg
            })
            .border_1()
            .border_color(if active {
                theme.accent
            } else {
                theme.subtle_border
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(move |s| if active { s } else { s.bg(hover_bg) })
            .on_click(on_click)
            .child(
                div()
                    .w(px(13.0))
                    .h(px(13.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(rgb_to_hsla(swatch_rgb, 1.0))
                    .border_1()
                    .border_color(swatch_dot_border(swatch_rgb, theme))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(active, |d| {
                        d.child(render_icon(IconName::Check, 9.0, check_fg))
                    }),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active { theme.text } else { theme.text_muted })
                    .whitespace_nowrap()
                    .child(label),
            )
            .into_any_element()
    }

    fn render_live_terminal_preview(&self, i18n: &I18nSnapshot, cx: &App) -> AnyElement {
        let preview_palette = self.state.preview_palette();
        let cursor_opacity = self.state.cursor_blink_style.opacity_at(
            self.cursor_phase_start.elapsed().as_secs_f32(),
            CursorBlinkStyle::DEFAULT_PERIOD_MS,
            cx.reduce_motion(),
        );
        render_mini_terminal_box(
            &preview_palette,
            self.state.cursor_blink_style,
            cursor_opacity,
            i18n,
            &self.theme,
        )
    }

    fn render_step_plugins(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let total = self.state.plugins.len();
        let enabled = self.state.enabled_plugin_count();
        let active_preset = self.state.active_preset();
        let hover_bg = theme.control_hover_bg;

        if total == 0 {
            return div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(self.render_step_heading(i18n))
                .child(
                    div()
                        .w_full()
                        .p(px(22.0))
                        .rounded(px(12.0))
                        .bg(theme.surface)
                        .border_1()
                        .border_color(theme.subtle_border)
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.0))
                        .child(render_icon(IconName::Terminal, 26.0, theme.accent))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(i18n.t("oobe.plugins.core_only.title").into_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(theme.text_muted)
                                .child(i18n.t("oobe.plugins.core_only.desc").into_owned()),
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
            presets_row = presets_row.child(
                div()
                    .id(format!("oobe-preset-{preset:?}"))
                    .px(px(10.0))
                    .py(px(5.0))
                    .rounded(px(7.0))
                    .flex_shrink_0()
                    .bg(if is_active {
                        theme.accent
                    } else {
                        theme.control_bg
                    })
                    .border_1()
                    .border_color(if is_active {
                        theme.accent
                    } else {
                        theme.subtle_border
                    })
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if is_active {
                        theme.accent_fg
                    } else {
                        theme.text
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| if is_active { s } else { s.bg(hover_bg) })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_preset(preset, cx);
                    }))
                    .child(i18n.t(preset.label_key()).into_owned()),
            );
        }

        // Dedicated "All On" quick action pill
        let all_on = enabled == total;
        presets_row = presets_row.child(
            div()
                .id("oobe-preset-all-on")
                .px(px(10.0))
                .py(px(5.0))
                .rounded(px(7.0))
                .flex_shrink_0()
                .bg(if all_on {
                    theme.accent_subtle_bg
                } else {
                    theme.control_bg
                })
                .border_1()
                .border_color(if all_on {
                    theme.accent
                } else {
                    theme.subtle_border
                })
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if all_on {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.enable_all_plugins(cx);
                }))
                .child(i18n.t("oobe.plugins.preset.all_on").into_owned()),
        );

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
                div()
                    .px(px(9.0))
                    .py(px(4.0))
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(theme.accent_subtle_bg)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.accent)
                    .whitespace_nowrap()
                    .child(count_label),
            );

        // Categorized 2-column plugin grid
        let mut categories_col = div().w_full().flex().flex_col().gap(px(14.0));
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
            let cat_en_s = cat_enabled.to_string();
            let cat_tot_s = cat_total.to_string();
            let cat_count = i18n.t_args(
                "oobe.plugins.cat.count",
                &[("enabled", &cat_en_s), ("total", &cat_tot_s)],
            );

            let cat_header = div()
                .w_full()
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
                        .child(render_icon(category.icon(), ICON_SM, theme.accent))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .child(i18n.t(category.label_key()).into_owned()),
                        ),
                )
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(1.5))
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .bg(theme.pill_bg)
                        .text_size(px(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .child(cat_count),
                );

            let mut cat_grid = div().w_full().flex().flex_col().gap(px(8.0));
            for pair in items.chunks(2) {
                let mut row = div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .gap(px(8.0));
                for &(idx, plugin) in pair {
                    row = row.child(self.render_plugin_card(idx, plugin, i18n, cx));
                }
                if pair.len() == 1 {
                    row = row.child(div().flex_1().min_w_0());
                }
                cat_grid = cat_grid.child(row);
            }

            categories_col = categories_col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(7.0))
                    .child(cat_header)
                    .child(cat_grid),
            );
        }

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(self.render_step_heading(i18n))
            .child(toolbar)
            .child(categories_col)
            .into_any_element()
    }

    fn render_plugin_card(
        &self,
        idx: usize,
        plugin: &OobePluginOption,
        i18n: &I18nSnapshot,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme.as_ref();
        let enabled = self.state.is_plugin_enabled(&plugin.id);
        let plugin_id = plugin.id.clone();
        let hover_bg = theme.control_hover_bg;

        let card_bg = if enabled {
            theme.surface
        } else {
            theme.control_bg
        };
        let card_border = if enabled {
            rgb_to_hsla(theme.palette.colors.accent, 0.42)
        } else {
            theme.subtle_border
        };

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

        let toggle = div()
            .w(px(32.0))
            .h(px(18.0))
            .p(px(2.0))
            .rounded_full()
            .flex_shrink_0()
            .bg(if enabled {
                theme.accent
            } else {
                theme.control_active_bg
            })
            .border_1()
            .border_color(if enabled {
                theme.accent
            } else {
                theme.elevated_border
            })
            .flex()
            .items_center()
            .when(enabled, Styled::justify_end)
            .when(!enabled, Styled::justify_start)
            .child(
                div()
                    .w(px(12.0))
                    .h(px(12.0))
                    .rounded_full()
                    .bg(rgb_to_hsla(RgbColor::WHITE, 0.98))
                    .shadow(thumb_shadow(theme)),
            );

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
                div()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .flex_shrink_0()
                    .bg(theme.accent_subtle_bg)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.accent)
                    .whitespace_nowrap()
                    .child(i18n.t("oobe.plugins.badge.recommended").into_owned()),
            );
        }

        for tag_key in &plugin.feature_tags {
            tags_row = tags_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .flex_shrink_0()
                    .bg(theme.pill_bg)
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .child(i18n.t(tag_key).into_owned()),
            );
        }

        for dep_id in &plugin.dependencies {
            let dep_missing = enabled && !self.state.is_plugin_enabled(dep_id);
            let dep_name = i18n.t(dependency_label_key(dep_id));
            let dep_text =
                i18n.t_args("oobe.plugins.badge.requires", &[("dep", dep_name.as_ref())]);
            tags_row = tags_row.child(
                div()
                    .px(px(6.0))
                    .py(px(1.5))
                    .rounded(px(4.0))
                    .flex_shrink_0()
                    .bg(if dep_missing {
                        rgb_to_hsla(theme.palette.colors.warning, 0.16)
                    } else {
                        theme.pill_bg
                    })
                    .text_size(px(9.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if dep_missing {
                        theme.warning
                    } else {
                        theme.text_muted
                    })
                    .whitespace_nowrap()
                    .child(dep_text),
            );
        }

        div()
            .id(ElementId::from(("oobe-plugin-card", idx)))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .p(px(10.0))
            .rounded(px(10.0))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .flex()
            .flex_col()
            .gap(px(6.0))
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_plugin(&plugin_id, cx);
            }))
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
                    .overflow_hidden()
                    .text_size(px(11.0))
                    .text_color(theme.text_muted)
                    .truncate()
                    .child(i18n.t(&plugin.desc_key).into_owned()),
            )
            .child(tags_row)
            .into_any_element()
    }

    fn render_step_ready(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let hover_bg = theme.control_hover_bg;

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

        // Theme summary mode badge + full pair/theme name (never truncated at 880px)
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
            color_badges = color_badges.child(summary_pill(
                i18n.t("oobe.summary.theme.system_accent").into_owned(),
                true,
                theme,
            ));
        } else if self.state.accent_override.is_some() {
            color_badges = color_badges.child(summary_pill(
                i18n.t("oobe.summary.theme.custom_accent").into_owned(),
                true,
                theme,
            ));
        }
        if self.state.bg_override.is_some() {
            color_badges = color_badges.child(summary_pill(
                i18n.t("oobe.summary.theme.custom_bg").into_owned(),
                false,
                theme,
            ));
        }
        if self.state.cursor_color_override.is_some() {
            color_badges = color_badges.child(summary_pill(
                i18n.t("oobe.summary.theme.custom_cursor").into_owned(),
                false,
                theme,
            ));
        }

        let edit_label = i18n.t("oobe.action.edit").into_owned();

        // Top 2-column summary cards (Language | Theme & Colors)
        let lang_card = div()
            .flex_1()
            .min_w_0()
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.subtle_border)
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
                            .child(render_icon(IconName::Sparkles, ICON_INLINE, theme.accent))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_muted)
                                    .truncate()
                                    .child(i18n.t("oobe.summary.language.title").into_owned()),
                            ),
                    )
                    .child(
                        div()
                            .id("oobe-summary-edit-lang")
                            .px(px(7.0))
                            .py(px(2.5))
                            .rounded(px(5.0))
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.accent)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go_to_step(OobeStep::Language, cx);
                            }))
                            .child(edit_label.clone()),
                    ),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text)
                    .truncate()
                    .child(lang_value),
            );

        let theme_card = div()
            .flex_1()
            .min_w_0()
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.subtle_border)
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
                            .child(render_icon(IconName::Palette, ICON_INLINE, theme.accent))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_muted)
                                    .whitespace_nowrap()
                                    .child(i18n.t("oobe.summary.theme.title").into_owned()),
                            )
                            .child(summary_pill(mode_badge_label, true, theme)),
                    )
                    .child(
                        div()
                            .id("oobe-summary-edit-theme")
                            .px(px(7.0))
                            .py(px(2.5))
                            .rounded(px(5.0))
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.accent)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go_to_step(OobeStep::ThemeAndColors, cx);
                            }))
                            .child(edit_label.clone()),
                    ),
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
            .child(color_badges);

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
                    div()
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .flex_shrink_0()
                        .bg(theme.control_bg)
                        .border_1()
                        .border_color(theme.subtle_border)
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(render_icon(plugin.icon(), 12.0, theme.accent))
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .whitespace_nowrap()
                                .child(i18n.t(&plugin.name_key).into_owned()),
                        ),
                );
            }
            chips.into_any_element()
        };

        let plugins_card = div()
            .w_full()
            .p(px(14.0))
            .rounded(px(12.0))
            .bg(theme.surface)
            .border_1()
            .border_color(theme.subtle_border)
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
                            .child(render_icon(IconName::Sliders, ICON_INLINE, theme.accent))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_muted)
                                    .whitespace_nowrap()
                                    .child(i18n.t("oobe.summary.plugins.title").into_owned()),
                            )
                            .child(summary_pill(preset_name, true, theme))
                            .child(summary_pill(count_pill, false, theme)),
                    )
                    .child(
                        div()
                            .id("oobe-summary-edit-plugins")
                            .px(px(7.0))
                            .py(px(2.5))
                            .rounded(px(5.0))
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.accent)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.go_to_step(OobeStep::Plugins, cx);
                            }))
                            .child(edit_label),
                    ),
            )
            .child(plugins_body);

        // Celebratory banner
        let ready_banner = div()
            .w_full()
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(theme.accent_subtle_bg)
            .border_1()
            .border_color(rgb_to_hsla(theme.palette.colors.accent, 0.42))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(14.0))
            .child(
                div()
                    .w(px(44.0))
                    .h(px(44.0))
                    .rounded(px(12.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(render_icon(IconName::Check, 22.0, theme.accent_fg)),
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
                            .child(i18n.t("oobe.step.4.title").into_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(theme.text_muted)
                            .child(i18n.t("oobe.step.4.subtitle").into_owned()),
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
            .child(ready_banner)
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_stretch()
                    .gap(px(12.0))
                    .child(lang_card)
                    .child(theme_card),
            )
            .child(plugins_card)
            .child(launch_hint)
            .into_any_element()
    }

    fn render_footer(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
        let theme = self.theme.as_ref();
        let hover_bg = theme.control_hover_bg;
        let is_first = self.state.step.is_first();
        let is_last = self.state.step.is_last();
        let primary_fg = theme.accent_fg;
        let primary_hover = rgb_to_hsla(theme.palette.colors.accent, 0.88);
        let text_color = theme.text;

        // Left: Back button (hidden on Step 1)
        let left_slot = if is_first {
            div().w(px(88.0)).flex_shrink_0().into_any_element()
        } else {
            div()
                .id("oobe-footer-back")
                .h(px(34.0))
                .px(px(14.0))
                .rounded(px(8.0))
                .flex_shrink_0()
                .bg(theme.control_bg)
                .border_1()
                .border_color(theme.subtle_border)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.go_prev(cx);
                }))
                .child(i18n.t("oobe.action.back").into_owned())
                .into_any_element()
        };

        // Center: Interactive step dots
        let mut dots = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .flex_shrink_0();
        for (idx, step) in OobeStep::ALL.into_iter().enumerate() {
            let active = self.state.step == step;
            dots = dots.child(
                div()
                    .id(ElementId::from(("oobe-dot", idx)))
                    .h(px(6.0))
                    .w(if active { px(20.0) } else { px(6.0) })
                    .rounded_full()
                    .flex_shrink_0()
                    .bg(if active {
                        theme.accent
                    } else {
                        theme.control_active_bg
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go_to_step(step, cx);
                    })),
            );
        }

        // Right: Skip link + Primary Next / Launch Pawsh button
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

        let right_slot = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .flex_shrink_0()
            .child(
                div()
                    .id("oobe-footer-skip")
                    .h(px(34.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover_bg).text_color(text_color))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.finish(true, window, cx);
                    }))
                    .child(i18n.t("oobe.action.skip").into_owned()),
            )
            .child(
                div()
                    .id("oobe-footer-primary")
                    .h(px(34.0))
                    .px(px(16.0))
                    .rounded(px(8.0))
                    .flex_shrink_0()
                    .bg(theme.accent)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(primary_fg)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |s| s.bg(primary_hover))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.go_next_or_finish(window, cx);
                    }))
                    .child(primary_label)
                    .child(render_icon(primary_icon, ICON_SM, primary_fg)),
            );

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
            .child(dots)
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
        let i18n = global_i18n().snapshot();
        let glass = GlassTokens::from_theme(&self.theme);

        let titlebar = self.render_titlebar(&i18n, &glass, cx);
        let stepper = self.render_stepper(&i18n, cx);
        let footer = self.render_footer(&i18n, cx);

        let step_content = match self.state.step {
            OobeStep::Language => self.render_step_language(&i18n, cx),
            OobeStep::ThemeAndColors => self.render_step_theme_and_colors(&i18n, cx),
            OobeStep::Plugins => self.render_step_plugins(&i18n, cx),
            OobeStep::Ready => self.render_step_ready(&i18n, cx),
        };

        let scroll_body = div()
            .id(ElementId::from((
                "oobe-step-scroll",
                self.state.step.index(),
            )))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .child(
                div()
                    .w_full()
                    .max_w(px(800.0))
                    .mx_auto()
                    .px(px(28.0))
                    .py(px(20.0))
                    .child(step_content),
            );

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
            .on_key_down(cx.listener(Self::on_key_down))
            .child(titlebar)
            .child(stepper)
            .child(scroll_body)
            .child(footer)
            .children(render_client_resize_handles(window))
    }
}

/// Computes a contrast-aware border ring for circular color swatches so white swatches stay
/// crisp on Light surfaces and near-black swatches stay crisp on Dark surfaces.
fn swatch_dot_border(swatch_rgb: RgbColor, theme: &ResolvedTheme) -> gpui::Hsla {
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

fn summary_pill(label: String, accented: bool, theme: &ResolvedTheme) -> AnyElement {
    div()
        .px(px(7.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .flex_shrink_0()
        .bg(if accented {
            theme.accent_subtle_bg
        } else {
            theme.pill_bg
        })
        .text_size(px(10.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if accented {
            theme.accent
        } else {
            theme.text_muted
        })
        .whitespace_nowrap()
        .child(label)
        .into_any_element()
}

fn preview_mono_font() -> Font {
    let chain = default_font_fallbacks();
    let plan = build_effective_font_plan(
        &chain,
        &[
            "JetBrains Mono",
            "Cascadia Code",
            "Menlo",
            "Consolas",
            "Monospace",
        ],
        |name| Some(name.to_string()),
        |name| !name.to_ascii_lowercase().contains("symbols nerd font"),
    );
    font_from_plan(&plan, false, false)
}

fn render_mini_terminal_box(
    palette: &ThemePalette,
    blink_style: CursorBlinkStyle,
    cursor_opacity: f32,
    i18n: &I18nSnapshot,
    ui_theme: &ResolvedTheme,
) -> AnyElement {
    let c = &palette.colors;
    let a = &palette.ansi;
    let mono = preview_mono_font();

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
        .border_color(rgb_to_hsla(c.border, 0.80))
        .bg(rgb_to_hsla(c.term_bg, 1.0))
        .flex()
        .flex_col()
        // Mini terminal chrome bar
        .child(
            div()
                .w_full()
                .h(px(28.0))
                .px(px(10.0))
                .bg(rgb_to_hsla(c.surface, 1.0))
                .border_b_1()
                .border_color(rgb_to_hsla(c.border, 0.55))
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
                                .text_color(rgb_to_hsla(c.text_muted, 1.0))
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
                                .bg(rgb_to_hsla(c.accent, 0.16))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb_to_hsla(c.accent, 1.0))
                                .whitespace_nowrap()
                                .child(palette.name.clone()),
                        )
                        .child(
                            div()
                                .px(px(6.0))
                                .py(px(1.5))
                                .rounded(px(4.0))
                                .bg(ui_theme.pill_bg)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb_to_hsla(c.text_muted, 1.0))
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
                                .text_color(rgb_to_hsla(c.accent, 1.0))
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
                                .text_color(rgb_to_hsla(c.term_fg, 1.0))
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
                                .text_color(rgb_to_hsla(c.term_fg, 0.92))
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
                                .text_color(rgb_to_hsla(c.accent, 1.0))
                                .font_weight(FontWeight::BOLD)
                                .whitespace_nowrap()
                                .child("❯"),
                        )
                        .child(
                            div()
                                .text_color(rgb_to_hsla(c.term_fg, 1.0))
                                .whitespace_nowrap()
                                .child("ssh prod-eu-01"),
                        )
                        .child(
                            div()
                                .w(px(7.5))
                                .h(px(14.0))
                                .rounded(px(2.0))
                                .flex_shrink_0()
                                .bg(rgb_to_hsla(c.cursor, cursor_opacity)),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::contrast_ratio;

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
}
