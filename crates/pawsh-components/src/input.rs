//! Text, search, and masked secret input controls with policy-aware focus halos,
//! caret breathing/blinking, and clear/reveal button micro-interactions.

use crate::button::{ButtonVariant, IconButton};
use crate::icon::{IconSource, render_svg_icon};
use crate::tokens::{ClickHandler, ComponentTheme, ControlSize, WhenExt, resolve_motion};
use gpui::{
    Animation, AnimationExt, AnyElement, App, ElementId, FontWeight, InteractiveElement,
    IntoElement, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, px,
};
use pawsh_motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SpringPreset, TransitionPreset,
    cursor_breathing_opacity, lerp_hsla, with_motion_value,
};
use std::rc::Rc;
use std::time::Duration;

fn render_animated_caret(
    policy: &MotionPolicy,
    height_px: f32,
    theme: &ComponentTheme,
) -> AnyElement {
    let caret_base = div()
        .w(px(1.5))
        .h(px(height_px))
        .flex_shrink_0()
        .rounded_full()
        .bg(theme.accent);

    if !policy.enabled || policy.effective_reduced_motion() {
        return caret_base.into_any_element();
    }

    if policy.allows_smooth_cursor() {
        let mut anim = Animation::new(Duration::from_millis(1060)).repeat_synced();
        let cap_fps = policy.max_fps().map_or(30.0, |fps| fps.min(30.0));
        anim = anim.with_max_fps(cap_fps);
        caret_base
            .with_animation("input-caret-breath", anim, |el, t| {
                el.opacity(cursor_breathing_opacity(t * 1.06))
            })
            .into_any_element()
    } else {
        // Low-power binary blink (2Hz wake cadence, zero continuous repainting).
        let anim = Animation::new(Duration::from_millis(1060))
            .repeat_synced()
            .with_max_fps(2.0);
        caret_base
            .with_animation("input-caret-blink", anim, |el, t| {
                el.opacity(if t < 0.5 { 1.0 } else { 0.0 })
            })
            .into_any_element()
    }
}

/// Reusable single-line text input presentation with animated focus ring/halo,
/// policy-aware caret breathing, optional leading icon, clear button, and trailing slot.
#[derive(IntoElement)]
pub struct TextInput {
    id: ElementId,
    value: SharedString,
    cursor_split: Option<(SharedString, SharedString)>,
    placeholder: Option<SharedString>,
    focused: bool,
    disabled: bool,
    invalid: bool,
    monospace: bool,
    size: ControlSize,
    leading_icon: Option<IconSource>,
    clear_icon: Option<IconSource>,
    clear_tooltip: Option<SharedString>,
    trailing: Option<AnyElement>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_focus: Option<ClickHandler>,
    on_clear: Option<ClickHandler>,
}

impl TextInput {
    /// Creates a [`TextInput`] displaying `value`.
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            cursor_split: None,
            placeholder: None,
            focused: false,
            disabled: false,
            invalid: false,
            monospace: false,
            size: ControlSize::Md,
            leading_icon: None,
            clear_icon: None,
            clear_tooltip: None,
            trailing: None,
            theme: *theme,
            motion: None,
            on_focus: None,
            on_clear: None,
        }
    }

    /// Renders the caret between `before` and `after` when focused (for mid-string editing).
    pub fn cursor_split(
        mut self,
        before: impl Into<SharedString>,
        after: impl Into<SharedString>,
    ) -> Self {
        self.cursor_split = Some((before.into(), after.into()));
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn monospace(mut self, monospace: bool) -> Self {
        self.monospace = monospace;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn leading_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.leading_icon = Some(icon.into());
        self
    }

    pub fn clear_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.clear_icon = Some(icon.into());
        self
    }

    pub fn clear_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.clear_tooltip = Some(tooltip.into());
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_focus(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(handler));
        self
    }

    pub fn on_clear(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TextInput {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let focused = self.focused && !self.disabled;
        let disabled = self.disabled;
        let invalid = self.invalid;
        let monospace = self.monospace;
        let value = self.value;
        let cursor_split = self.cursor_split;
        let placeholder = self.placeholder;
        let leading_icon = self.leading_icon;
        let clear_icon = self.clear_icon;
        let clear_tooltip = self.clear_tooltip;
        let trailing = self.trailing;
        let on_focus = self.on_focus;
        let on_clear = self.on_clear;
        let size = self.size;
        let height = size.height_px();
        let font_px = size.font_size_px();
        let icon_px = size.icon_size_px();
        let radius = size.radius_px();
        let caret_h = (font_px + 2.5).min(height - 8.0);
        let target = if focused { 1.0 } else { 0.0 };

        let rest_border = if invalid {
            theme.danger.alpha(0.75)
        } else {
            theme.border_subtle
        };
        let focus_border = if invalid {
            theme.danger
        } else {
            theme.focus_ring
        };
        let rest_bg = theme.control_bg;
        let focus_bg = if theme.is_light {
            theme.surface
        } else {
            theme.elevated.alpha(0.75)
        };
        let hover_border = if invalid {
            theme.danger
        } else {
            theme.border_overlay
        };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let border = lerp_hsla(rest_border, focus_border, clamped);
                let bg = lerp_hsla(rest_bg, focus_bg, clamped);
                let icon_color = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text_muted, theme.accent, clamped)
                };

                let is_empty = match &cursor_split {
                    Some((before, after)) => before.is_empty() && after.is_empty(),
                    None => value.is_empty(),
                };

                let mut text_row = div()
                    .flex_1()
                    .min_w(px(0.0))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .whitespace_nowrap()
                    .text_size(px(font_px))
                    .font_weight(FontWeight::NORMAL)
                    .when(monospace, |d| d.font_family("monospace"));

                if is_empty {
                    if focused {
                        text_row = text_row.child(render_animated_caret(&policy, caret_h, &theme));
                    }
                    if let Some(ph) = placeholder {
                        text_row = text_row.child(
                            div()
                                .min_w(px(0.0))
                                .truncate()
                                .text_color(theme.text_muted.alpha(0.75))
                                .child(ph),
                        );
                    }
                } else if let Some((before, after)) = cursor_split {
                    let text_color = if disabled {
                        theme.disabled_text()
                    } else {
                        theme.text
                    };
                    text_row = text_row.text_color(text_color);
                    if !before.is_empty() {
                        text_row = text_row.child(before);
                    }
                    if focused {
                        text_row = text_row.child(render_animated_caret(&policy, caret_h, &theme));
                    }
                    if !after.is_empty() {
                        text_row = text_row.child(after);
                    }
                } else {
                    let text_color = if disabled {
                        theme.disabled_text()
                    } else {
                        theme.text
                    };
                    text_row = text_row
                        .text_color(text_color)
                        .child(div().min_w(px(0.0)).truncate().child(value));
                    if focused {
                        text_row = text_row.child(render_animated_caret(&policy, caret_h, &theme));
                    }
                }

                let mut field = root
                    .id("text-input-box")
                    .w_full()
                    .h(px(height))
                    .px(px(9.0))
                    .rounded(px(radius))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .when(
                        policy.allows_animated_shadows() && clamped > 0.01 && !invalid,
                        |d| d.shadow(theme.focus_halo_shadow(clamped)),
                    )
                    .when_some(leading_icon, |d, ic| {
                        d.child(render_svg_icon(ic, icon_px, icon_color))
                    })
                    .child(text_row);

                if !is_empty
                    && !disabled
                    && let (Some(ic), Some(clear_cb)) = (clear_icon, on_clear)
                {
                    let mut btn = IconButton::new("input-clear-btn", ic, &theme)
                        .variant(ButtonVariant::Ghost)
                        .box_size(18.0)
                        .icon_size(12.0)
                        .radius(4.0)
                        .motion(policy)
                        .on_click(move |w, cx| clear_cb(w, cx));
                    if let Some(tip) = clear_tooltip {
                        btn = btn.tooltip(tip);
                    }
                    field = field.child(div().flex_shrink_0().child(btn).motion_enter(
                        "input-clear-enter",
                        &policy,
                        TransitionPreset::Fade,
                    ));
                }

                if let Some(extra) = trailing {
                    field = field.child(div().flex_shrink_0().child(extra));
                }

                if !disabled {
                    field = field
                        .cursor_text()
                        .when(!focused, |d| d.hover(move |s| s.border_color(hover_border)))
                        .when_some(on_focus, |d, handler| {
                            d.on_click(move |_, window, cx| handler(window, cx))
                        });
                }

                div().w_full().child(field)
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Search field composed over [`TextInput`] with leading search icon, optional match count badge,
/// and smooth clear button reveal.
#[derive(IntoElement)]
pub struct SearchInput {
    id: ElementId,
    value: SharedString,
    placeholder: Option<SharedString>,
    result_count: Option<SharedString>,
    search_icon: IconSource,
    clear_icon: Option<IconSource>,
    clear_tooltip: Option<SharedString>,
    focused: bool,
    disabled: bool,
    size: ControlSize,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_focus: Option<ClickHandler>,
    on_clear: Option<ClickHandler>,
}

impl SearchInput {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        search_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            placeholder: None,
            result_count: None,
            search_icon: search_icon.into(),
            clear_icon: None,
            clear_tooltip: None,
            focused: false,
            disabled: false,
            size: ControlSize::Sm,
            theme: *theme,
            motion: None,
            on_focus: None,
            on_clear: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn result_count(mut self, badge: impl Into<SharedString>) -> Self {
        self.result_count = Some(badge.into());
        self
    }

    pub fn clear_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.clear_icon = Some(icon.into());
        self
    }

    pub fn clear_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.clear_tooltip = Some(tooltip.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_focus(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(handler));
        self
    }

    pub fn on_clear(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SearchInput {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let mut input = TextInput::new(self.id, self.value, &self.theme)
            .leading_icon(self.search_icon)
            .focused(self.focused)
            .disabled(self.disabled)
            .size(self.size);

        if let Some(ph) = self.placeholder {
            input = input.placeholder(ph);
        }
        if let Some(ic) = self.clear_icon {
            input = input.clear_icon(ic);
        }
        if let Some(tip) = self.clear_tooltip {
            input = input.clear_tooltip(tip);
        }
        if let Some(count) = self.result_count {
            input = input.trailing(
                div()
                    .px(px(5.0))
                    .py(px(1.5))
                    .rounded(px(self.theme.radius_xs))
                    .bg(self.theme.pill_bg)
                    .text_size(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.theme.text_muted)
                    .child(count),
            );
        }
        if let Some(p) = self.motion {
            input = input.motion(p);
        }
        if let Some(cb) = self.on_focus {
            input = input.on_focus(move |w, cx| cb(w, cx));
        }
        if let Some(cb) = self.on_clear {
            input = input.on_clear(move |w, cx| cb(w, cx));
        }
        input
    }
}

/// Masked password / token input with integrated eye reveal toggle.
#[derive(IntoElement)]
pub struct SecretInput {
    id: ElementId,
    value: SharedString,
    placeholder: Option<SharedString>,
    revealed: bool,
    focused: bool,
    disabled: bool,
    invalid: bool,
    size: ControlSize,
    leading_icon: Option<IconSource>,
    eye_icon: IconSource,
    eye_off_icon: IconSource,
    reveal_tooltips: Option<(SharedString, SharedString)>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_focus: Option<ClickHandler>,
    on_toggle_reveal: Option<ClickHandler>,
}

impl SecretInput {
    pub fn new(
        id: impl Into<ElementId>,
        value: impl Into<SharedString>,
        revealed: bool,
        eye_icon: impl Into<IconSource>,
        eye_off_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
            placeholder: None,
            revealed,
            focused: false,
            disabled: false,
            invalid: false,
            size: ControlSize::Md,
            leading_icon: None,
            eye_icon: eye_icon.into(),
            eye_off_icon: eye_off_icon.into(),
            reveal_tooltips: None,
            theme: *theme,
            motion: None,
            on_focus: None,
            on_toggle_reveal: None,
        }
    }

    pub fn placeholder(mut self, placeholder: impl Into<SharedString>) -> Self {
        self.placeholder = Some(placeholder.into());
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn leading_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.leading_icon = Some(icon.into());
        self
    }

    pub fn reveal_tooltips(
        mut self,
        show: impl Into<SharedString>,
        hide: impl Into<SharedString>,
    ) -> Self {
        self.reveal_tooltips = Some((show.into(), hide.into()));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_focus(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_focus = Some(Rc::new(handler));
        self
    }

    pub fn on_toggle_reveal(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle_reveal = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for SecretInput {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let display_value: SharedString = if self.revealed || self.value.is_empty() {
            self.value
        } else {
            let count = self.value.chars().count();
            SharedString::from("•".repeat(count))
        };

        let toggle_icon = if self.revealed {
            self.eye_off_icon
        } else {
            self.eye_icon
        };
        let mut reveal_btn = IconButton::new("secret-reveal-btn", toggle_icon, &self.theme)
            .variant(ButtonVariant::Ghost)
            .box_size(20.0)
            .icon_size(13.0)
            .radius(4.0)
            .disabled(self.disabled)
            .motion(policy);
        if let Some((show_tip, hide_tip)) = self.reveal_tooltips {
            reveal_btn = reveal_btn.tooltip(if self.revealed { hide_tip } else { show_tip });
        }
        if let Some(cb) = self.on_toggle_reveal {
            reveal_btn = reveal_btn.on_click(move |w, cx| cb(w, cx));
        }

        let mut input = TextInput::new(self.id, display_value, &self.theme)
            .focused(self.focused)
            .disabled(self.disabled)
            .invalid(self.invalid)
            .size(self.size)
            .trailing(reveal_btn);

        if let Some(ph) = self.placeholder {
            input = input.placeholder(ph);
        }
        if let Some(ic) = self.leading_icon {
            input = input.leading_icon(ic);
        }
        if let Some(p) = self.motion {
            input = input.motion(p);
        }
        if let Some(cb) = self.on_focus {
            input = input.on_focus(move |w, cx| cb(w, cx));
        }
        input
    }
}
