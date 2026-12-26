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
use crate::tokens::{ClickHandler, ComponentTheme, ControlSize, WhenExt, resolve_motion, ui_rem};
use gpui_kit::{
    AnyElement, App, AppContext, BorderStyle, Bounds, BoxShadow, Corners, Edges, Element,
    ElementId, FocusHandle, FontWeight, GlobalElementId, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, KeyDownEvent, LayoutId, ParentElement, Pixels, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, canvas, div, px, quad,
    transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionPolicy, MotionTokens, SpringPreset, lerp_f32, lerp_hsla,
    with_hover_motion, with_motion_value,
};
use std::cell::RefCell;
use std::panic::Location;
use std::rc::Rc;

/// Custom track element that prepaints all segment children first (capturing each segment's exact
/// layout bounds via invisible canvas probes), then paints the sliding active pill behind them at
/// the interpolated `(left_px, width_px)` coordinates on the very first frame with zero extra
/// layout passes or redraws.
struct MeasuredPillTrack {
    inner: AnyElement,
    seg_bounds: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
    animated_idx: f32,
    count: usize,
    pill_bg: Hsla,
    pill_border: Hsla,
    pill_radius: f32,
    pill_shadow: Vec<BoxShadow>,
    #[cfg(test)]
    test_pill_bounds: Option<Rc<RefCell<Option<Bounds<Pixels>>>>>,
}

struct MeasuredPillPrepaintState {
    pill_bounds: Bounds<Pixels>,
}

impl Element for MeasuredPillTrack {
    type RequestLayoutState = ();
    type PrepaintState = MeasuredPillPrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.inner.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        // Clear previous frame's measurements before prepainting current segment children.
        {
            let mut slots = self.seg_bounds.borrow_mut();
            slots.clear();
            slots.resize(self.count, None);
        }

        self.inner.prepaint(window, cx);

        let n = self.count.max(1);
        let max_pos = (n.saturating_sub(1)) as f32;
        let pos = self.animated_idx.clamp(0.0, max_pos);

        let measured = self.seg_bounds.borrow();
        let all_valid = measured.len() == n
            && measured
                .iter()
                .all(|slot| slot.is_some_and(|b| b.size.width > px(0.5)));

        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "pos is clamped to 0.0..=(n - 1) before flooring to a segment index"
        )]
        let i0 = (pos.floor() as usize).min(n - 1);
        let i1 = (i0 + 1).min(n - 1);
        let pill_bounds = if all_valid
            && let (Some(b0), Some(b1)) = (
                measured.get(i0).copied().flatten(),
                measured.get(i1).copied().flatten(),
            ) {
            let frac = (pos - i0 as f32).clamp(0.0, 1.0);
            let left = lerp_f32(f32::from(b0.origin.x), f32::from(b1.origin.x), frac);
            let width = lerp_f32(f32::from(b0.size.width), f32::from(b1.size.width), frac);
            Bounds::new(
                gpui_kit::point(px(left), bounds.origin.y),
                gpui_kit::size(px(width), bounds.size.height),
            )
        } else {
            // Fallback to equal 1/n fractions before segment bounds are measured.
            let n_f = n as f32;
            let total_w = f32::from(bounds.size.width);
            let seg_w = total_w / n_f;
            Bounds::new(
                gpui_kit::point(bounds.origin.x + px(seg_w * pos), bounds.origin.y),
                gpui_kit::size(px(seg_w), bounds.size.height),
            )
        };

        #[cfg(test)]
        if let Some(ref probe) = self.test_pill_bounds {
            *probe.borrow_mut() = Some(pill_bounds);
        }

        MeasuredPillPrepaintState { pill_bounds }
    }

    fn paint(
        &mut self,
        _global_id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _state: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let radii = Corners::all(px(self.pill_radius));
        if !self.pill_shadow.is_empty() {
            window.paint_drop_shadows(prepaint.pill_bounds, radii, &self.pill_shadow);
        }
        window.paint_quad(quad(
            prepaint.pill_bounds,
            radii,
            self.pill_bg,
            Edges::all(px(1.0)),
            self.pill_border,
            BorderStyle::Solid,
        ));
        self.inner.paint(window, cx);
    }
}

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
    #[cfg(test)]
    test_pill_bounds: Option<Rc<RefCell<Option<Bounds<Pixels>>>>>,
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
            #[cfg(test)]
            test_pill_bounds: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_pill_bounds_probe(
        mut self,
        probe: Rc<RefCell<Option<Bounds<Pixels>>>>,
    ) -> Self {
        self.test_pill_bounds = Some(probe);
        self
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

    /// Convenience alias for `.full_width(false)` so the control hugs its segment contents
    /// cleanly inside horizontal [`crate::SettingRow`]s without squishing sibling labels.
    pub fn compact(self) -> Self {
        self.full_width(false)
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

        // Exact ControlSize outer height & radius parity with sibling Button / Chip / TextInput.
        let ctrl = theme.metrics.control(size);
        let outer_h = ctrl.height;
        let font_px = size.font_size_px();
        let icon_px = (size.icon_size_px() - 1.0).max(11.0);
        let outer_radius = ctrl.radius;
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
                    if theme.high_contrast {
                        (theme.elevated, theme.accent, theme.text, theme.accent)
                    } else if theme.is_light {
                        (theme.surface, theme.border_subtle, theme.text, theme.accent)
                    } else {
                        (theme.elevated, theme.specular_rim, theme.text, theme.accent)
                    }
                }
                SegmentedPillStyle::Accent => (
                    theme.accent_subtle,
                    theme.accent.alpha(if theme.high_contrast {
                        1.0
                    } else if theme.is_light {
                        0.42
                    } else {
                        0.46
                    }),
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
        let hover_bg = theme.control_hover.alpha(0.85);
        let seg_pad_x = if full_width {
            theme.metrics.segmented_full_pad_x
        } else {
            ctrl.segmented_padding_x
        };
        #[cfg(test)]
        let test_pill_bounds = self.test_pill_bounds;

        with_motion_value(
            self.id,
            div(),
            clamped_idx as f32,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |track_root, animated_idx| {
                let max_pos = (count.saturating_sub(1)) as f32;
                let pos = animated_idx.clamp(0.0, max_pos);
                let seg_bounds = Rc::new(RefCell::new(vec![None; count]));

                let mut inner = div()
                    .relative()
                    .h_full()
                    .when(full_width, |d| d.w_full().min_w(ui_rem(0.0)))
                    .flex()
                    .items_center();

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
                    let bounds_probe_ref = Rc::clone(&seg_bounds);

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

                            let bounds_probe = canvas(
                                move |bounds, _window, _cx| {
                                    let mut slots = bounds_probe_ref.borrow_mut();
                                    if idx < slots.len() {
                                        slots[idx] = Some(bounds);
                                    }
                                },
                                |_bounds, (), _window, _cx| {},
                            )
                            .absolute()
                            .inset_0();

                            let mut seg = div()
                                .id(("seg-item", idx))
                                .relative()
                                .h_full()
                                .when(full_width, |d| {
                                    d.flex_1().min_w(ui_rem(0.0)).overflow_hidden()
                                })
                                .when(!full_width, Styled::flex_shrink_0)
                                .px(ui_rem(seg_pad_x))
                                .rounded(ui_rem(inner_radius))
                                .bg(bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(ui_rem(5.0))
                                .text_size(ui_rem(font_px))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(fg)
                                .child(bounds_probe)
                                .when_some(leading, |d, el| {
                                    d.child(div().flex_shrink_0().child(el))
                                })
                                .when_some(icon, |d, ic| {
                                    d.child(render_svg_icon(ic, icon_px, icon_fg))
                                })
                                .child(
                                    div()
                                        .min_w(ui_rem(0.0))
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

                let measured_track = MeasuredPillTrack {
                    inner: inner.into_any_element(),
                    seg_bounds,
                    animated_idx: pos,
                    count,
                    pill_bg,
                    pill_border,
                    pill_radius: inner_radius,
                    pill_shadow,
                    #[cfg(test)]
                    test_pill_bounds,
                };

                track_root
                    .h(ui_rem(outer_h))
                    .p(ui_rem(2.0))
                    .rounded(ui_rem(outer_radius))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(theme.border_subtle)
                    .when(full_width, |d| d.w_full().min_w(ui_rem(0.0)))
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
                    .child(measured_track)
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
        let ctrl = theme.metrics.control(size);
        let height_px = ctrl.height;
        let font_px = size.font_size_px();
        let icon_px = size.icon_size_px();
        let radius_px = ctrl.radius;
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
                            .min_w(ui_rem(0.0))
                            .h(ui_rem(height_px))
                            .px(ui_rem(6.0))
                            .rounded(ui_rem(radius_px))
                            .overflow_hidden()
                            .bg(bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap(ui_rem(5.0))
                            .text_size(ui_rem(font_px))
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
                                    .min_w(ui_rem(0.0))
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

                div().flex_1().min_w(ui_rem(0.0)).child(opt_el)
            },
        )
        .channel(MotionChannel::Control)
    }
}
