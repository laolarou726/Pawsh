//! Reusable quiet native GPUI 0.3 widgets shared across Core Preferences and all UI plugins.

use crate::icons::{ICON_SM, IconName, render_icon};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, App, Bounds, BoxShadow, CursorStyle, DispatchPhase, Div, Element, ElementId,
    FontWeight, GlobalElementId, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement, IntoElement, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Style, Styled,
    Window, div, point, px, relative,
};
use pawsh_core::RgbColor;
use std::cell::Cell;
use std::panic::Location;
use std::rc::Rc;

/// Callback invoked when a user clicks or drags to a position (`0.0..=1.0`) along a continuous slider.
pub type SliderPickHandler = Rc<dyn Fn(f32, &mut Window, &mut App)>;

/// Horizontal hit slop extending beyond the slider track so the 14px thumb stays grabbable at 0% / 100%.
const SLIDER_THUMB_HIT_SLOP_PX: f32 = 4.0;
const SLIDER_DRAG_EPSILON: f32 = 1e-4;

#[inline]
fn normalized_slider_position(x: Pixels, bounds: Bounds<Pixels>) -> f32 {
    let width = f32::from(bounds.size.width);
    let x_val = f32::from(x);
    if !width.is_finite() || width <= f32::EPSILON || !x_val.is_finite() {
        return 0.0;
    }
    ((x_val - f32::from(bounds.origin.x)) / width).clamp(0.0, 1.0)
}

#[inline]
fn slider_hit_bounds(track_bounds: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds {
        origin: point(
            track_bounds.origin.x - px(SLIDER_THUMB_HIT_SLOP_PX),
            track_bounds.origin.y,
        ),
        size: gpui::size(
            track_bounds.size.width + px(SLIDER_THUMB_HIT_SLOP_PX * 2.0),
            track_bounds.size.height,
        ),
    }
}

#[derive(Clone, Default)]
struct SliderDragState {
    dragging: Rc<Cell<bool>>,
    last_emitted: Rc<Cell<Option<f32>>>,
}

struct SliderDragPrepaint {
    hitbox: Hitbox,
    state: SliderDragState,
}

struct SliderDragOverlay {
    id: ElementId,
    disabled: bool,
    on_pick: SliderPickHandler,
}

impl Element for SliderDragOverlay {
    type RequestLayoutState = ();
    type PrepaintState = SliderDragPrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = relative(1.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let state = window.with_element_state::<SliderDragState, _>(
            id.expect("SliderDragOverlay requires ElementId"),
            |prev, _| {
                let state = prev.unwrap_or_default();
                (state.clone(), state)
            },
        );
        if self.disabled {
            state.dragging.set(false);
            state.last_emitted.set(None);
        }
        let hitbox = window.insert_hitbox(slider_hit_bounds(bounds), HitboxBehavior::Normal);
        SliderDragPrepaint { hitbox, state }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        _cx: &mut App,
    ) {
        if self.disabled {
            return;
        }
        let hitbox = prepaint.hitbox.clone();
        let state = prepaint.state.clone();

        if state.dragging.get() {
            window.set_window_cursor_style(CursorStyle::PointingHand);
        } else {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        }

        // Mouse down (bubble): begin drag and emit initial position immediately.
        let down_hitbox = hitbox.clone();
        let down_dragging = Rc::clone(&state.dragging);
        let down_last = Rc::clone(&state.last_emitted);
        let down_cb = Rc::clone(&self.on_pick);
        window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
            if phase == DispatchPhase::Bubble
                && event.button == MouseButton::Left
                && down_hitbox.is_hovered(window)
            {
                let t = normalized_slider_position(event.position.x, bounds);
                down_dragging.set(true);
                down_last.set(Some(t));
                cx.stop_propagation();
                window.refresh();
                down_cb(t, window, cx);
            }
        });

        // Mouse move (capture): track pointer anywhere in/outside bounds while dragging.
        let move_dragging = Rc::clone(&state.dragging);
        let move_last = Rc::clone(&state.last_emitted);
        let move_cb = Rc::clone(&self.on_pick);
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !move_dragging.get() {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) {
                move_dragging.set(false);
                move_last.set(None);
                window.refresh();
                return;
            }
            let t = normalized_slider_position(event.position.x, bounds);
            cx.stop_propagation();
            if move_last
                .get()
                .is_none_or(|prev| (t - prev).abs() >= SLIDER_DRAG_EPSILON)
            {
                move_last.set(Some(t));
                move_cb(t, window, cx);
            }
        });

        // Mouse up (capture): end drag cleanly.
        let up_dragging = Rc::clone(&state.dragging);
        let up_last = Rc::clone(&state.last_emitted);
        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && up_dragging.get()
            {
                up_dragging.set(false);
                up_last.set(None);
                cx.stop_propagation();
                window.refresh();
            }
        });
    }
}

fn slider_drag_overlay(id_prefix: &'static str, disabled: bool, on_pick: SliderPickHandler) -> Div {
    div().absolute().inset_0().child(SliderDragOverlay {
        id: ElementId::NamedInteger(SharedString::new_static(id_prefix), 0),
        disabled,
        on_pick,
    })
}

/// Fluent `.when(cond, f)` helper for clean GPUI builder chains.
pub trait WhenExt: Sized {
    fn when(self, condition: bool, f: impl FnOnce(Self) -> Self) -> Self {
        if condition { f(self) } else { self }
    }
}

impl<T> WhenExt for T {}

/// Subtle elevation shadow for docked slide-over panels and floating popovers.
pub fn overlay_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    let base = if theme.palette.is_light {
        RgbColor::from_u32(0x181C2A)
    } else {
        RgbColor::BLACK
    };
    let alpha = theme.elevation_shadow_alpha;
    vec![
        BoxShadow {
            color: rgb_to_hsla(base, alpha),
            offset: point(px(-8.0), px(8.0)),
            blur_radius: px(28.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: rgb_to_hsla(base, alpha * 0.45),
            offset: point(px(0.0), px(2.0)),
            blur_radius: px(6.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// Crisp soft shadow under floating slider thumbs and toggle knobs.
pub fn thumb_shadow(theme: &ResolvedTheme) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: rgb_to_hsla(
            RgbColor::BLACK,
            if theme.palette.is_light { 0.20 } else { 0.45 },
        ),
        offset: point(px(0.0), px(1.0)),
        blur_radius: px(4.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

/// Quiet 1px horizontal section separator.
pub fn section_divider(theme: &ResolvedTheme) -> Div {
    div()
        .w_full()
        .h(px(1.0))
        .bg(theme.divider_hairline)
        .my(px(2.0))
}

/// Understated `11px` muted section label with optional right-side caption.
pub fn section_header(
    title: impl Into<SharedString>,
    trailing: Option<SharedString>,
    theme: &ResolvedTheme,
) -> Div {
    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(title.into()),
        );

    if let Some(right_text) = trailing {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(right_text),
        );
    }
    row
}

/// Quiet selectable pill chip.
pub fn quiet_chip(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    active: bool,
    disabled: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let bg = if active {
        theme.accent_subtle_bg
    } else {
        theme.control_bg
    };
    let hover_bg = if active {
        rgb_to_hsla(
            theme.palette.colors.accent,
            if theme.palette.is_light { 0.19 } else { 0.22 },
        )
    } else {
        theme.control_hover_bg
    };
    let text = if disabled {
        rgb_to_hsla(theme.palette.colors.text_muted, 0.45)
    } else if active {
        theme.accent
    } else {
        theme.text_muted
    };
    let hover_text = if active { theme.accent } else { theme.text };

    let mut el = div()
        .id(id.into())
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(8.0))
        .py(px(4.0))
        .rounded(px(6.0))
        .bg(bg)
        .text_size(px(11.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(text)
        .child(label.into());

    if !disabled {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg).text_color(hover_text))
            .on_click(move |_, window, cx| {
                on_click(window, cx);
            });
    }
    el
}

/// Quiet icon+label inline action button for secondary/primary actions.
pub fn icon_action_button(
    id: impl Into<SharedString>,
    icon: IconName,
    label: impl Into<SharedString>,
    primary: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (bg, hover_bg, fg) = if primary {
        (
            theme.accent_subtle_bg,
            rgb_to_hsla(
                theme.palette.colors.accent,
                if theme.palette.is_light { 0.20 } else { 0.24 },
            ),
            theme.accent,
        )
    } else {
        (theme.control_bg, theme.control_hover_bg, theme.text)
    };

    div()
        .id(id.into())
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(9.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(bg)
        .flex()
        .items_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            on_click(window, cx);
        })
        .child(render_icon(icon, ICON_SM, fg))
        .child(label.into())
}

/// Compact square SVG icon button.
pub fn quiet_icon_button(
    id: impl Into<SharedString>,
    icon: IconName,
    icon_size: f32,
    box_size: f32,
    disabled: bool,
    theme: &ResolvedTheme,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let fg = if disabled {
        rgb_to_hsla(theme.palette.colors.text_muted, 0.35)
    } else {
        theme.text_muted
    };
    let hover_bg = theme.control_hover_bg;

    let mut el = div()
        .id(id.into())
        .w(px(box_size))
        .h(px(box_size))
        .flex_shrink_0()
        .rounded(px(6.0))
        .flex()
        .items_center()
        .justify_center()
        .child(render_icon(icon, icon_size, fg));

    if !disabled {
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .on_click(move |_, window, cx| {
                on_click(window, cx);
            });
    }
    el
}

/// Sleek continuous `6px` rounded bar slider with floating `14px` circular thumb.
pub fn continuous_fill_slider(
    id_prefix: &'static str,
    normalized: f32,
    disabled: bool,
    theme: &ResolvedTheme,
    on_pick: SliderPickHandler,
) -> AnyElement {
    let frac = normalized.clamp(0.0, 1.0);
    let track_bg = if theme.palette.is_light {
        rgb_to_hsla(RgbColor::new(24, 28, 42), 0.16)
    } else {
        theme.control_active_bg
    };
    let fill_bg = if disabled {
        rgb_to_hsla(theme.palette.colors.text_muted, 0.30)
    } else {
        theme.accent
    };
    let thumb_bg = if disabled {
        rgb_to_hsla(theme.palette.colors.border, 0.90)
    } else {
        rgb_to_hsla(RgbColor::WHITE, 0.98)
    };
    let thumb_ring = if disabled {
        theme.subtle_border
    } else if theme.palette.is_light {
        rgb_to_hsla(theme.palette.colors.accent, 0.65)
    } else {
        rgb_to_hsla(RgbColor::BLACK, 0.25)
    };

    div()
        .flex_1()
        .min_w(px(48.0))
        .h(px(22.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .child(
                    div()
                        .w_full()
                        .h(px(6.0))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(track_bg)
                        .child(div().h_full().w(relative(frac)).rounded_full().bg(fill_bg)),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(frac))
                        .ml(px(-7.0))
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded_full()
                        .bg(thumb_bg)
                        .border_1()
                        .border_color(thumb_ring)
                        .shadow(thumb_shadow(theme)),
                )
                .child(slider_drag_overlay(id_prefix, disabled, on_pick)),
        )
        .into_any_element()
}

/// Sleek continuous `6px` rounded gradient spectrum slider (for RGB & HSL color channels).
pub fn continuous_gradient_slider(
    id_prefix: &'static str,
    normalized: f32,
    thumb_color: RgbColor,
    sample_stop: impl Fn(f32) -> RgbColor,
    theme: &ResolvedTheme,
    on_pick: SliderPickHandler,
) -> AnyElement {
    const VISUAL_STOPS: usize = 32;
    let frac = normalized.clamp(0.0, 1.0);

    let mut spectrum = div()
        .w_full()
        .h(px(6.0))
        .rounded_full()
        .overflow_hidden()
        .flex();
    for idx in 0..VISUAL_STOPS {
        let t = idx as f32 / (VISUAL_STOPS - 1) as f32;
        let c = sample_stop(t);
        spectrum = spectrum.child(div().flex_1().h_full().bg(rgb_to_hsla(c, 1.0)));
    }

    let thumb_outer_border = if theme.palette.is_light {
        rgb_to_hsla(RgbColor::new(24, 28, 42), 0.36)
    } else {
        rgb_to_hsla(RgbColor::BLACK, 0.35)
    };

    div()
        .flex_1()
        .min_w(px(48.0))
        .h(px(22.0))
        .px(px(7.0))
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .w_full()
                .h_full()
                .flex()
                .items_center()
                .child(spectrum)
                .child(
                    div()
                        .absolute()
                        .left(relative(frac))
                        .ml(px(-7.0))
                        .w(px(14.0))
                        .h(px(14.0))
                        .p(px(1.5))
                        .rounded_full()
                        .bg(rgb_to_hsla(RgbColor::WHITE, 0.96))
                        .border_1()
                        .border_color(thumb_outer_border)
                        .shadow(thumb_shadow(theme))
                        .child(
                            div()
                                .size_full()
                                .rounded_full()
                                .bg(rgb_to_hsla(thumb_color, 1.0)),
                        ),
                )
                .child(slider_drag_overlay(id_prefix, false, on_pick)),
        )
        .into_any_element()
}

/// Borderless native preference toggle switch row.
pub fn toggle_row(
    id: impl Into<SharedString>,
    title: impl Into<SharedString>,
    subtitle: impl Into<SharedString>,
    enabled: bool,
    theme: &ResolvedTheme,
    on_toggle: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let track_bg = if enabled {
        theme.accent
    } else if theme.palette.is_light {
        rgb_to_hsla(RgbColor::new(24, 28, 42), 0.22)
    } else {
        theme.control_active_bg
    };
    let track_border = if enabled {
        rgb_to_hsla(theme.palette.colors.accent, 0.0)
    } else {
        theme.subtle_border
    };
    let knob_color = rgb_to_hsla(RgbColor::WHITE, 0.98);
    let hover_bg = theme.control_hover_bg;

    div()
        .id(id.into())
        .w_full()
        .px(px(6.0))
        .py(px(7.0))
        .rounded(px(7.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            on_toggle(window, cx);
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(theme.text_muted)
                        .child(subtitle.into()),
                ),
        )
        .child(
            div()
                .w(px(34.0))
                .h(px(19.0))
                .flex_shrink_0()
                .rounded_full()
                .bg(track_bg)
                .border_1()
                .border_color(track_border)
                .p(px(1.5))
                .flex()
                .items_center()
                .when(enabled, Styled::justify_end)
                .when(!enabled, Styled::justify_start)
                .child(
                    div()
                        .w(px(14.0))
                        .h(px(14.0))
                        .rounded_full()
                        .bg(knob_color)
                        .shadow(thumb_shadow(theme)),
                ),
        )
}

/// Compact segmented control option inside a recessed track.
pub fn segmented_option(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    icon: Option<IconName>,
    active: bool,
    theme: &ResolvedTheme,
    on_select: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let fg: Hsla = if active { theme.text } else { theme.text_muted };
    let icon_fg: Hsla = if active {
        theme.accent
    } else {
        theme.text_muted
    };
    let hover_bg = theme.control_hover_bg;
    let active_bg = theme.control_active_bg;

    let mut el = div()
        .id(id.into())
        .flex_1()
        .min_w(px(0.0))
        .h(px(26.0))
        .px(px(6.0))
        .rounded(px(6.0))
        .overflow_hidden()
        .bg(if active {
            active_bg
        } else {
            rgb_to_hsla(theme.palette.colors.surface, 0.0)
        })
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.0))
        .text_size(px(11.5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .cursor_pointer()
        .hover(move |s| s.bg(if active { active_bg } else { hover_bg }))
        .on_click(move |_, window, cx| {
            on_select(window, cx);
        });

    if let Some(ic) = icon {
        el = el.child(render_icon(ic, ICON_SM, icon_fg));
    }
    el.child(
        div()
            .min_w(px(0.0))
            .whitespace_nowrap()
            .truncate()
            .child(label.into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn normalized_slider_position_maps_and_clamps() {
        let bounds = Bounds::new(point(px(100.0), px(20.0)), size(px(200.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(100.0), bounds), 0.0);
        assert_eq!(normalized_slider_position(px(200.0), bounds), 0.5);
        assert_eq!(normalized_slider_position(px(300.0), bounds), 1.0);
        assert_eq!(normalized_slider_position(px(40.0), bounds), 0.0);
        assert_eq!(normalized_slider_position(px(420.0), bounds), 1.0);
    }

    #[test]
    fn normalized_slider_position_handles_degenerate_inputs() {
        let zero = Bounds::new(point(px(50.0), px(0.0)), size(px(0.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(50.0), zero), 0.0);
        let neg = Bounds::new(point(px(50.0), px(0.0)), size(px(-10.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(60.0), neg), 0.0);
        let valid = Bounds::new(point(px(50.0), px(0.0)), size(px(100.0), px(22.0)));
        assert_eq!(normalized_slider_position(px(f32::NAN), valid), 0.0);
    }

    #[test]
    fn slider_hit_bounds_expands_horizontally_only() {
        let track = Bounds::new(point(px(100.0), px(20.0)), size(px(200.0), px(22.0)));
        let hit = slider_hit_bounds(track);
        assert_eq!(hit.origin.x, px(100.0 - SLIDER_THUMB_HIT_SLOP_PX));
        assert_eq!(hit.origin.y, track.origin.y);
        assert_eq!(hit.size.width, px(200.0 + SLIDER_THUMB_HIT_SLOP_PX * 2.0));
        assert_eq!(hit.size.height, track.size.height);
    }
}
