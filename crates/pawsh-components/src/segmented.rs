//! Segmented controls featuring a unified spring-gliding active pill indicator.
//!
//! - [`SegmentedControl`]: renders a single recessed track with an `absolute`-positioned sliding
//!   pill driven by [`pawsh_motion::with_motion_value`] (`MotionChannel::Control`) — **zero
//!   layout thrash** and smooth text/icon color handoff as the pill crosses segments.
//! - [`SegmentedOption`]: standalone segment pill for custom/legacy segmented tracks.

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, RovingDirection, RovingKeyHandler,
    RovingOrientation, apply_focus_ring, is_activation_key, roving_direction_for_key,
    step_roving_index,
};
use crate::icon::{IconSource, render_svg_icon};
use crate::overlay::TooltipView;
use crate::tokens::{ClickHandler, ComponentTheme, ControlSize, WhenExt, resolve_motion};
use gpui::{
    AnyElement, App, AppContext, ElementId, FocusHandle, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement,
    Styled, Window, div, px, relative, transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionPolicy, MotionTokens, SpringPreset, lerp_hsla, with_hover_motion,
    with_motion_value,
};
use std::rc::Rc;

/// Callback invoked when the user selects a segment index in [`SegmentedControl`].
pub type SegmentChangeHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Visual appearance of the sliding active pill in [`SegmentedControl`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SegmentedPillStyle {
    /// Quiet native elevated pill (`theme.elevated` + subtle specular hairline + shadow).
    #[default]
    Elevated,
    /// Accent-tinted pill (`theme.accent_subtle` + accent ring + accent text).
    Accent,
}

/// Single segment item descriptor passed to [`SegmentedControl`].
pub struct SegmentedItem {
    pub label: SharedString,
    pub icon: Option<IconSource>,
    pub leading: Option<AnyElement>,
    pub disabled: bool,
    pub tooltip: Option<SharedString>,
    pub on_select: Option<ClickHandler>,
}

impl SegmentedItem {
    /// Creates a new enabled segment item with `label`.
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            icon: None,
            leading: None,
            disabled: false,
            tooltip: None,
            on_select: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Prepends a custom leading element (e.g. a color dot or mini glyph) before the label.
    pub fn leading(mut self, element: impl IntoElement) -> Self {
        self.leading = Some(element.into_any_element());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tooltip.into());
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

/// Multi-option segmented control with a single smoothly sliding active pill indicator.
#[derive(IntoElement)]
pub struct SegmentedControl {
    id: ElementId,
    items: Vec<SegmentedItem>,
    active_index: usize,
    theme: ComponentTheme,
    size: ControlSize,
    pill_style: SegmentedPillStyle,
    full_width: bool,
    disabled: bool,
    motion: Option<MotionPolicy>,
    on_change: Option<SegmentChangeHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
}

impl SegmentedControl {
    /// Creates a segmented control from `items` with `active_index` selected.
    pub fn new(
        id: impl Into<ElementId>,
        items: Vec<SegmentedItem>,
        active_index: usize,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            active_index,
            theme: *theme,
            size: ControlSize::Sm,
            pill_style: SegmentedPillStyle::Elevated,
            full_width: true,
            disabled: false,
            motion: None,
            on_change: None,
            a11y: A11yProps::new().role(ComponentA11yRole::TabList),
            focus_handle: None,
        }
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn pill_style(mut self, style: SegmentedPillStyle) -> Self {
        self.pill_style = style;
        self
    }

    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    /// Disables the entire control and visually mutes the active sliding pill indicator.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_change(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }
}

impl FocusableControl for SegmentedControl {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::TabList);
        }
        props.disabled = self.disabled || self.items.iter().all(|i| i.disabled);
        props
    }
}

impl RenderOnce for SegmentedControl {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.items.len();
        if count == 0 {
            return div().into_any_element();
        }

        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let clamped_idx = self.active_index.min(count - 1);
        let pill_style = self.pill_style;
        let full_width = self.full_width;
        let all_disabled = self.disabled || self.items.iter().all(|i| i.disabled);
        let size = self.size;
        let items = self.items;
        let on_change = self.on_change;
        let focus_handle = self.focus_handle;
        let show_focus_ring = !all_disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let item_enabled_flags: Vec<bool> = items
            .iter()
            .map(|item| !all_disabled && !item.disabled)
            .collect();
        let item_callbacks: Vec<Option<ClickHandler>> =
            items.iter().map(|item| item.on_select.clone()).collect();
        let on_change_for_keys = on_change.clone();
        let motion_override = self.motion;

        // Exact ControlSize outer height parity with sibling Button / Chip / TextInput.
        let outer_h = size.height_px();
        let font_px = size.font_size_px();
        let icon_px = (size.icon_size_px() - 1.0).max(11.0);
        let outer_radius = size.radius_px();
        let inner_radius = (outer_radius - 2.0).max(3.0);

        let (pill_bg, pill_border, active_text, active_icon) = if all_disabled {
            (
                theme.control_bg,
                theme.border_subtle,
                theme.disabled_text(),
                theme.disabled_text(),
            )
        } else {
            match pill_style {
                SegmentedPillStyle::Elevated => {
                    if theme.is_light {
                        (theme.surface, theme.border_subtle, theme.text, theme.accent)
                    } else {
                        (theme.elevated, theme.specular_rim, theme.text, theme.accent)
                    }
                }
                SegmentedPillStyle::Accent => (
                    theme.accent_subtle,
                    theme.accent.alpha(if theme.is_light { 0.42 } else { 0.46 }),
                    theme.accent,
                    theme.accent,
                ),
            }
        };
        let pill_shadow = if all_disabled {
            Vec::new()
        } else {
            theme.control_shadow()
        };
        let hover_bg = theme.control_hover.alpha(0.65);

        with_motion_value(
            self.id,
            div(),
            clamped_idx as f32,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |track_root, animated_idx| {
                let n = count as f32;
                let max_pos = (count.saturating_sub(1)) as f32;
                let pos = animated_idx.clamp(0.0, max_pos);

                let sliding_pill = div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(relative(pos / n))
                    .w(relative(1.0 / n))
                    .rounded(px(inner_radius))
                    .bg(pill_bg)
                    .border_1()
                    .border_color(pill_border)
                    .when(!pill_shadow.is_empty(), |d| d.shadow(pill_shadow));

                let mut inner = div()
                    .relative()
                    .h_full()
                    .when(full_width, |d| d.w_full().min_w(px(0.0)))
                    .flex()
                    .items_center()
                    .child(sliding_pill);

                for (idx, item) in items.into_iter().enumerate() {
                    let is_active = idx == clamped_idx;
                    let item_disabled = all_disabled || item.disabled;
                    let focus = (1.0 - (pos - idx as f32).abs()).clamp(0.0, 1.0);
                    let base_fg = if item_disabled {
                        theme.disabled_text()
                    } else {
                        lerp_hsla(theme.text_muted, active_text, focus)
                    };
                    let base_icon_fg = if item_disabled {
                        theme.disabled_text()
                    } else {
                        lerp_hsla(theme.text_muted, active_icon, focus)
                    };
                    let hover_enabled = !item_disabled && !is_active;
                    let on_select = item.on_select;
                    let on_change = on_change.clone();
                    let leading = item.leading;
                    let icon = item.icon;
                    let label = item.label;
                    let tip = item.tooltip;

                    let seg = with_hover_motion(
                        ("seg-item-hover", idx),
                        hover_enabled,
                        &policy,
                        move |hover_t| {
                            let bg = lerp_hsla(transparent_black(), hover_bg, hover_t);
                            let fg = if hover_enabled {
                                lerp_hsla(base_fg, theme.text, hover_t)
                            } else {
                                base_fg
                            };
                            let icon_fg = if hover_enabled {
                                lerp_hsla(base_icon_fg, theme.text, hover_t)
                            } else {
                                base_icon_fg
                            };

                            let mut seg = div()
                                .id(("seg-item", idx))
                                .relative()
                                .flex_1()
                                .h_full()
                                .when(full_width, |d| d.min_w(px(0.0)).overflow_hidden())
                                .when(!full_width, Styled::flex_shrink_0)
                                .px(px(8.0))
                                .rounded(px(inner_radius))
                                .bg(bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(5.0))
                                .text_size(px(font_px))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(fg)
                                .when_some(leading, |d, el| {
                                    d.child(div().flex_shrink_0().child(el))
                                })
                                .when_some(icon, |d, ic| {
                                    d.child(render_svg_icon(ic, icon_px, icon_fg))
                                })
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .whitespace_nowrap()
                                        .when(full_width, Styled::truncate)
                                        .child(label),
                                );

                            if let Some(tip) = tip {
                                seg = seg.tooltip(move |_window, cx| {
                                    let p = resolve_motion(motion_override, cx);
                                    cx.new(|_| TooltipView::new(tip.clone(), None, &theme, p))
                                        .into()
                                });
                            }

                            if !item_disabled {
                                seg = seg.cursor_pointer().on_click(move |_, window, cx| {
                                    if let Some(ref f) = on_select {
                                        f(window, cx);
                                    }
                                    if let Some(ref f) = on_change {
                                        f(idx, window, cx);
                                    }
                                });
                            }

                            seg
                        },
                    );

                    inner = inner.child(seg);
                }

                track_root
                    .h(px(outer_h))
                    .p(px(2.0))
                    .rounded(px(outer_radius))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .when(full_width, |d| d.w_full().min_w(px(0.0)))
                    .when(!full_width, Styled::flex_shrink_0)
                    .when(show_focus_ring, |d| apply_focus_ring(d, true, &theme))
                    .when_some(focus_handle, |d, fh| {
                        d.track_focus(&fh)
                            .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                                if all_disabled {
                                    return;
                                }
                                if let Some(dir) = roving_direction_for_key(
                                    &ev.keystroke,
                                    RovingOrientation::Horizontal,
                                ) && let Some(next_idx) =
                                    step_roving_index(clamped_idx, count, dir, |i| {
                                        item_enabled_flags.get(i).copied().unwrap_or(false)
                                    })
                                    && next_idx != clamped_idx
                                {
                                    cx.stop_propagation();
                                    if let Some(Some(cb)) = item_callbacks.get(next_idx) {
                                        cb(window, cx);
                                    }
                                    if let Some(ref f) = on_change_for_keys {
                                        f(next_idx, window, cx);
                                    }
                                }
                            })
                    })
                    .child(inner)
            },
        )
        .channel(MotionChannel::Control)
        .into_any_element()
    }
}

/// Standalone segmented option pill for custom recessed tracks (smoothly blends active state
/// via [`with_motion_value`]).
#[derive(IntoElement)]
pub struct SegmentedOption {
    id: ElementId,
    label: SharedString,
    icon: Option<IconSource>,
    active: bool,
    disabled: bool,
    size: ControlSize,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_select: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
    on_roving_key: Option<RovingKeyHandler>,
}

impl SegmentedOption {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            active,
            disabled: false,
            size: ControlSize::Sm,
            theme: *theme,
            motion: None,
            on_select: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Tab),
            focus_handle: None,
            on_roving_key: None,
        }
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_role(mut self, role: ComponentA11yRole) -> Self {
        self.a11y.role = Some(role);
        self
    }

    pub fn a11y_selected(mut self, selected: bool) -> Self {
        self.a11y.selected = Some(selected);
        self
    }

    pub fn focus_ring(mut self, focused: bool) -> Self {
        self.a11y.focus_ring = focused;
        self
    }

    pub fn focus_handle(mut self, handle: FocusHandle) -> Self {
        self.focus_handle = Some(handle);
        self
    }

    pub fn on_roving_key(
        mut self,
        handler: impl Fn(RovingDirection, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_roving_key = Some(Rc::new(handler));
        self
    }
}

impl FocusableControl for SegmentedOption {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.label.clone());
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Tab);
        }
        if props.selected.is_none() {
            props.selected = Some(self.active);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for SegmentedOption {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active = self.active;
        let disabled = self.disabled;
        let label = self.label;
        let icon = self.icon;
        let on_select = self.on_select;
        let focus_handle = self.focus_handle;
        let on_roving_key = self.on_roving_key;
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let hover_bg = theme.control_hover;
        let active_bg = theme.control_active;
        let size = self.size;
        let height_px = size.height_px();
        let font_px = size.font_size_px();
        let icon_px = size.icon_size_px();
        let radius_px = size.radius_px();
        let target = if active && !disabled { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.micro,
            move |root, t| {
                let t = t.clamp(0.0, 1.0);
                let base_bg = lerp_hsla(transparent_black(), active_bg, t);
                let base_fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text_muted, theme.text, t)
                };
                let base_icon_fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text_muted, theme.accent, t)
                };
                let hover_bg_target = lerp_hsla(hover_bg, active_bg, t);
                let hover_icon_target = lerp_hsla(theme.text, theme.accent, t);

                let opt_el =
                    with_hover_motion("seg-opt-hover", !disabled, &policy, move |hover_t| {
                        let bg = lerp_hsla(base_bg, hover_bg_target, hover_t);
                        let fg = if disabled {
                            base_fg
                        } else {
                            lerp_hsla(base_fg, theme.text, hover_t)
                        };
                        let icon_fg = if disabled {
                            base_icon_fg
                        } else {
                            lerp_hsla(base_icon_fg, hover_icon_target, hover_t)
                        };

                        let mut el = root
                            .id("seg-opt-body")
                            .flex_1()
                            .min_w(px(0.0))
                            .h(px(height_px))
                            .px(px(6.0))
                            .rounded(px(radius_px))
                            .overflow_hidden()
                            .bg(bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(px(5.0))
                            .text_size(px(font_px))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(fg)
                            .when(show_focus_ring, |d| apply_focus_ring(d, true, &theme))
                            .when_some(icon, |d, ic| d.child(render_svg_icon(ic, icon_px, icon_fg)))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(label),
                            );

                        if !disabled {
                            let key_select = on_select.clone();
                            let key_roving = on_roving_key;
                            el = el
                                .cursor_pointer()
                                .when_some(focus_handle, |d, fh| {
                                    d.track_focus(&fh).on_key_down(
                                        move |ev: &KeyDownEvent, window, cx| {
                                            if is_activation_key(&ev.keystroke) {
                                                cx.stop_propagation();
                                                if let Some(ref handler) = key_select {
                                                    handler(window, cx);
                                                }
                                            } else if let Some(dir) = roving_direction_for_key(
                                                &ev.keystroke,
                                                RovingOrientation::Horizontal,
                                            ) && let Some(ref handler) = key_roving
                                            {
                                                cx.stop_propagation();
                                                handler(dir, window, cx);
                                            }
                                        },
                                    )
                                })
                                .when_some(on_select, |d, handler| {
                                    d.on_click(move |_, window, cx| handler(window, cx))
                                });
                        }
                        el
                    });

                div().flex_1().min_w(px(0.0)).child(opt_el)
            },
        )
        .channel(MotionChannel::Control)
    }
}
