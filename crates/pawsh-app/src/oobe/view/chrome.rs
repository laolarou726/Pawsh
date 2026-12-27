use crate::i18n::WorkbenchKey;
use crate::oobe::i18n::OobeKey;
use crate::oobe::state::OobeStep;
use gpui_kit::{
    AnyElement, Context, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Window, WindowControlArea,
    div, point, px, rgba,
};
use pawsh_core::I18nSnapshot;
use pawsh_ui::components::{Button, ButtonVariant, ControlSize, Icon, StepItem, Stepper};
use pawsh_ui::icons::{ICON_INLINE, IconName, render_icon};
use pawsh_ui::motion::{
    MotionChannel, MotionExt, MotionTokens, PrepaintMotionElement, SmoothScrollExt, SpringPreset,
    lerp_hsla, with_hover_motion, with_motion_value,
};
#[cfg(target_os = "macos")]
use pawsh_ui::window_chrome::MACOS_TRAFFIC_LIGHT_INSET;
use pawsh_ui::window_chrome::{WindowControls, handle_titlebar_drag_mouse_down};
use pawsh_ui::{I18nUiExt, WhenExt, ui_rem};
use std::sync::Arc;

use super::preview::MiniTerminalColors;
use super::{OOBE_TITLEBAR_HEIGHT, OobeWindowView, StepRenderCtx};

impl OobeWindowView {
    pub(super) fn wrap_stagger<E: Styled + IntoElement + 'static>(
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

    pub(super) fn render_titlebar(&self, i18n: &I18nSnapshot) -> AnyElement {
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

    pub(super) fn render_stepper(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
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

    pub(super) fn render_step_heading(&self, step: OobeStep, i18n: &I18nSnapshot) -> AnyElement {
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

    pub(super) fn render_disclosure_header(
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

    pub(super) fn render_step_layer(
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

    pub(super) fn render_footer(&self, i18n: &I18nSnapshot, cx: &mut Context<Self>) -> AnyElement {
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
