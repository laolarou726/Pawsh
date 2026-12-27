use crate::oobe::i18n::OobeKey;
use crate::terminal_pane::font_plan::{font_from_plan, resolve_window_font_plan};
use gpui_kit::{
    AnyElement, App, Font, FontWeight, Hsla, IntoElement, ParentElement, Styled, Task, Window, div,
};
use pawsh_config::default_font_fallbacks;
use pawsh_core::{CursorBlinkStyle, I18nSnapshot, ThemePalette};
use pawsh_ui::motion::{EasingCurve, MotionPolicy, lerp_hsla};
use pawsh_ui::theme_runtime::rgb_to_hsla;
use pawsh_ui::{I18nUiExt, ui_rem};
use std::time::{Duration, Instant};

use super::{PREVIEW_BLEND_BASE_MS, schedule_oobe_wake};

/// Smoothly interpolated Step 2 mini-terminal palette colors (`Hsla`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MiniTerminalColors {
    pub(super) term_bg: Hsla,
    surface: Hsla,
    border: Hsla,
    term_fg: Hsla,
    text_muted: Hsla,
    accent: Hsla,
    cursor: Hsla,
}

impl MiniTerminalColors {
    pub(super) fn from_palette(palette: &ThemePalette) -> Self {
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

    pub(super) fn lerp(a: Self, b: Self, t: f32) -> Self {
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
pub(super) struct PreviewPaletteBlend {
    from: MiniTerminalColors,
    to: MiniTerminalColors,
    pub(super) current: MiniTerminalColors,
    started_at: Option<Instant>,
    duration: Duration,
    wake: Option<(Instant, Task<()>)>,
}

impl PreviewPaletteBlend {
    pub(super) fn settled(palette: &ThemePalette) -> Self {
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

    pub(super) fn retarget(&mut self, palette: &ThemePalette, policy: &MotionPolicy, now: Instant) {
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

    pub(super) fn snap_to(&mut self, colors: MiniTerminalColors) {
        self.from = colors;
        self.to = colors;
        self.current = colors;
        self.started_at = None;
        self.wake = None;
    }

    pub(super) fn advance_to(&mut self, now: Instant) -> MiniTerminalColors {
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

    pub(super) fn tick_with_cx(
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
    pub(super) fn is_animating(&self) -> bool {
        self.started_at.is_some()
    }
}

pub(super) fn preview_mono_font(window: &Window) -> Font {
    let chain = default_font_fallbacks();
    let plan = resolve_window_font_plan(&chain, window.text_system());
    font_from_plan(&plan, false, false)
}

pub(super) fn render_mini_terminal_box(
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
