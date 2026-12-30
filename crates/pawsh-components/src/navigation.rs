//! Navigation, tab bar, sidebar rail, breadcrumb, and wizard step-progress components.
//!
//! Includes:
//! - [`TabPill`]: active specular rim + animated bottom accent indicator + hover close reveal
//! - [`NavGroupHeader`] & [`NavRailItem`]: animated left `3px` accent bar indicator
//! - [`Stepper`] & [`StepItem`]: animated connector fill bars + GPU-scaled checkmark pop-in
//! - [`StepDots`]: morphing `6px ↔ 20px` active step indicator pills (ideal for OOBE footers)
//! - [`BreadcrumbBar`]: clickable path segments with icon separators

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, RovingDirection, RovingKeyHandler,
    RovingOrientation, apply_inset_focus_ring, is_activation_key, roving_direction_for_key,
};
use crate::button::{ButtonVariant, IconButton};
use crate::icon::{Icon, IconSource, render_svg_icon};
use crate::surface::StatusDot;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, WhenExt, composite_hsla_over, element_group_name,
    ensure_readable_fg, hover_motion_is_animated, resolve_motion, ui_rem,
};
use gpui_kit::component::breadcrumb::{Breadcrumb, BreadcrumbItem};
use gpui_kit::{
    AnyElement, App, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, relative, transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, SpringPreset, TransitionPreset, lerp_f32,
    lerp_hsla, with_hover_motion, with_motion_value,
};
use std::rc::Rc;

/// Callback taking a selected item/step index.
pub type IndexClickHandler = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// Resolved color palette for [`TabPill`] across rest, hover, pressed, and active states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TabPillColors {
    pub unselected_fg: Hsla,
    pub unselected_hover_bg: Hsla,
    pub unselected_hover_fg: Hsla,
    pub unselected_pressed_bg: Hsla,
    pub selected_bg: Hsla,
    pub selected_hover_bg: Hsla,
    pub selected_fg: Hsla,
    pub selected_icon_fg: Hsla,
    pub selected_border: Hsla,
}

/// Resolves all background and foreground tokens for [`TabPill`] while guaranteeing WCAG AA
/// (`>= 4.5:1`) on focused standard themes and WCAG AAA (`>= 7.0:1`) on high-contrast themes.
#[must_use]
pub fn resolve_tab_pill_colors(theme: &ComponentTheme) -> TabPillColors {
    // Preserve intentional unfocused-window titlebar dimming (`text.a < 0.99`) on standard themes
    // while still enforcing a >= 3.0:1 floor; full AA/AAA thresholds apply to all focused themes.
    let min_contrast = if theme.high_contrast {
        7.0
    } else if theme.text.a < 0.99 {
        3.0
    } else {
        4.5
    };

    let surface_opaque = theme.surface.alpha(1.0);
    let bg_opaque = theme.bg.alpha(1.0);
    let unselected_hover_bg = theme.control_hover;
    let unselected_pressed_bg = theme.control_active;
    let selected_bg = theme.elevated;

    let hover_over_surface = composite_hsla_over(unselected_hover_bg, surface_opaque);
    let hover_over_bg = composite_hsla_over(unselected_hover_bg, bg_opaque);
    let pressed_over_surface = composite_hsla_over(unselected_pressed_bg, surface_opaque);
    let pressed_over_bg = composite_hsla_over(unselected_pressed_bg, bg_opaque);
    let selected_over_surface = composite_hsla_over(selected_bg, surface_opaque);
    let selected_over_bg = composite_hsla_over(selected_bg, bg_opaque);

    let unselected_fg = if theme.high_contrast {
        ensure_readable_fg(
            theme.text_muted,
            theme.text,
            surface_opaque,
            bg_opaque,
            min_contrast,
        )
    } else {
        theme.text_muted
    };
    let unselected_hover_fg = ensure_readable_fg(
        ensure_readable_fg(
            theme.text,
            theme.text,
            hover_over_surface,
            hover_over_bg,
            min_contrast,
        ),
        theme.text,
        pressed_over_surface,
        pressed_over_bg,
        min_contrast,
    );
    let selected_fg = ensure_readable_fg(
        theme.text,
        theme.text,
        selected_over_surface,
        selected_over_bg,
        min_contrast,
    );
    let selected_icon_fg = ensure_readable_fg(
        theme.accent,
        selected_fg,
        selected_over_surface,
        selected_over_bg,
        if theme.high_contrast { 7.0 } else { 3.0 },
    );
    let selected_border = if theme.high_contrast {
        theme.border_overlay
    } else {
        theme.border_subtle
    };

    TabPillColors {
        unselected_fg,
        unselected_hover_bg,
        unselected_hover_fg,
        unselected_pressed_bg,
        selected_bg,
        selected_hover_bg: selected_bg,
        selected_fg,
        selected_icon_fg,
        selected_border,
    }
}

/// Resolved color palette for [`NavRailItem`] across rest, hover, and selected states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NavRailColors {
    pub unselected_fg: Hsla,
    pub unselected_hover_bg: Hsla,
    pub unselected_hover_fg: Hsla,
    pub selected_bg: Hsla,
    pub selected_hover_bg: Hsla,
    pub selected_fg: Hsla,
    pub selected_icon_fg: Hsla,
}

/// Resolves background and foreground tokens for [`NavRailItem`] with WCAG contrast guarantees.
#[must_use]
pub fn resolve_nav_rail_colors(theme: &ComponentTheme, disabled: bool) -> NavRailColors {
    if disabled {
        let muted = theme.disabled_text();
        return NavRailColors {
            unselected_fg: muted,
            unselected_hover_bg: transparent_black(),
            unselected_hover_fg: muted,
            selected_bg: theme.accent_subtle,
            selected_hover_bg: theme.accent_subtle,
            selected_fg: muted,
            selected_icon_fg: muted,
        };
    }

    let min_contrast = if theme.high_contrast { 7.0 } else { 4.5 };
    let surface_opaque = theme.surface.alpha(1.0);
    let bg_opaque = theme.bg.alpha(1.0);
    let unselected_hover_bg = theme.control_hover;
    let selected_bg = theme.accent_subtle;
    let selected_hover_bg = theme.accent_subtle_hover();

    let hover_over_surface = composite_hsla_over(unselected_hover_bg, surface_opaque);
    let hover_over_bg = composite_hsla_over(unselected_hover_bg, bg_opaque);
    let sel_over_surface = composite_hsla_over(selected_bg, surface_opaque);
    let sel_over_bg = composite_hsla_over(selected_bg, bg_opaque);
    let sel_hover_over_surface = composite_hsla_over(selected_hover_bg, surface_opaque);
    let sel_hover_over_bg = composite_hsla_over(selected_hover_bg, bg_opaque);

    let unselected_fg = if theme.high_contrast {
        ensure_readable_fg(
            theme.text_muted,
            theme.text,
            surface_opaque,
            bg_opaque,
            min_contrast,
        )
    } else {
        theme.text_muted
    };
    let unselected_hover_fg = ensure_readable_fg(
        theme.text,
        theme.text,
        hover_over_surface,
        hover_over_bg,
        min_contrast,
    );
    let selected_fg = ensure_readable_fg(
        ensure_readable_fg(
            theme.text,
            theme.text,
            sel_over_surface,
            sel_over_bg,
            min_contrast,
        ),
        theme.text,
        sel_hover_over_surface,
        sel_hover_over_bg,
        min_contrast,
    );
    let selected_icon_fg = ensure_readable_fg(
        theme.accent,
        selected_fg,
        sel_hover_over_surface,
        sel_hover_over_bg,
        if theme.high_contrast { 7.0 } else { 3.0 },
    );

    NavRailColors {
        unselected_fg,
        unselected_hover_bg,
        unselected_hover_fg,
        selected_bg,
        selected_hover_bg,
        selected_fg,
        selected_icon_fg,
    }
}

/// Titlebar/workbench tab pill with animated bottom accent underline, active specular top hairline,
/// optional status dot, hover-revealed close button, and optional `TabEnter` mount reveal.
#[derive(IntoElement)]
pub struct TabPill {
    id: ElementId,
    title: SharedString,
    active: bool,
    icon: Option<IconSource>,
    status_color: Option<Hsla>,
    status_pulsing: bool,
    badge: Option<AnyElement>,
    close_icon: Option<IconSource>,
    close_tooltip: Option<(SharedString, Option<SharedString>)>,
    animate_enter: bool,
    min_width: Option<f32>,
    max_width: f32,
    height: Option<f32>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_select: Option<ClickHandler>,
    on_close: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
    on_roving_key: Option<RovingKeyHandler>,
}

impl TabPill {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        active: bool,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            active,
            icon: None,
            status_color: None,
            status_pulsing: false,
            badge: None,
            close_icon: None,
            close_tooltip: None,
            animate_enter: false,
            min_width: None,
            max_width: 210.0,
            height: None,
            theme: *theme,
            motion: None,
            on_select: None,
            on_close: None,
            a11y: A11yProps::new().role(ComponentA11yRole::Tab),
            focus_handle: None,
            on_roving_key: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn status_color(mut self, color: Hsla) -> Self {
        self.status_color = Some(color);
        self
    }

    /// Gently pulses the status dot (e.g. while a remote session is connecting or reconnecting).
    pub fn status_pulsing(mut self, pulsing: bool) -> Self {
        self.status_pulsing = pulsing;
        self
    }

    pub fn badge(mut self, badge: impl IntoElement) -> Self {
        self.badge = Some(badge.into_any_element());
        self
    }

    pub fn close_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.close_icon = Some(icon.into());
        self
    }

    pub fn close_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.close_tooltip = Some((tooltip.into(), None));
        self
    }

    pub fn close_tooltip_with_shortcut(
        mut self,
        tooltip: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
    ) -> Self {
        self.close_tooltip = Some((tooltip.into(), Some(shortcut.into())));
        self
    }

    pub fn animate_enter(mut self, animate: bool) -> Self {
        self.animate_enter = animate;
        self
    }

    /// Sets a minimum width so short tab titles (e.g. `zsh`/`pwsh`) fill their slot evenly.
    pub fn min_width(mut self, width_px: f32) -> Self {
        self.min_width = Some(width_px);
        self
    }

    pub fn max_width(mut self, width_px: f32) -> Self {
        self.max_width = width_px;
        self
    }

    /// Overrides the default density-aware tab height (`26.0` Comfortable / `22.0` Compact).
    pub fn height(mut self, height_px: f32) -> Self {
        self.height = Some(height_px);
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

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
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

impl FocusableControl for TabPill {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.title.clone());
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Tab);
        }
        if props.selected.is_none() {
            props.selected = Some(self.active);
        }
        props.tab_index = Some(if self.active { 0 } else { -1 });
        props
    }
}

impl RenderOnce for TabPill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active = self.active;
        let title = self.title;
        let icon = self.icon;
        let status_color = self.status_color;
        let status_pulsing = self.status_pulsing;
        let badge = self.badge;
        let close_icon = self.close_icon;
        let close_tooltip = self.close_tooltip;
        let min_width = self.min_width;
        let max_width = self.max_width;
        let height = self
            .height
            .unwrap_or_else(|| theme.metrics.control(ControlSize::Sm).height);
        let on_select = self.on_select;
        let on_close = self.on_close;
        let focus_handle = self.focus_handle;
        let on_roving_key = self.on_roving_key;
        let show_focus_ring = self.a11y.focus_ring
            || focus_handle
                .as_ref()
                .is_some_and(|fh| fh.is_focused(window));
        let a11y_label = self.a11y.label.unwrap_or_else(|| title.clone());
        let allow_detent = !policy.effective_reduced_motion();
        let animated_hover = hover_motion_is_animated(&policy);
        let colors = resolve_tab_pill_colors(&theme);
        let target = if active { 1.0 } else { 0.0 };
        let enter_id = self.id.clone();
        let dot_pulse_id = element_group_name("tab-dot", &self.id);
        let close_btn_id = element_group_name("tab-close", &self.id);

        let body = with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let base_bg = lerp_hsla(transparent_black(), colors.selected_bg, clamped);
                let base_fg = lerp_hsla(colors.unselected_fg, colors.selected_fg, clamped);
                let base_icon_fg =
                    lerp_hsla(colors.unselected_fg, colors.selected_icon_fg, clamped);
                let border = lerp_hsla(transparent_black(), colors.selected_border, clamped);
                let hover_bg_target = lerp_hsla(
                    colors.unselected_hover_bg,
                    colors.selected_hover_bg,
                    clamped,
                );
                let hover_fg_target =
                    lerp_hsla(colors.unselected_hover_fg, colors.selected_fg, clamped);
                let hover_icon_target =
                    lerp_hsla(colors.unselected_hover_fg, colors.selected_icon_fg, clamped);

                let tab_el = with_hover_motion("tab-pill-hover", true, &policy, move |hover_t| {
                    let bg = lerp_hsla(base_bg, hover_bg_target, hover_t);
                    let fg = lerp_hsla(base_fg, hover_fg_target, hover_t);
                    let icon_fg = lerp_hsla(base_icon_fg, hover_icon_target, hover_t);
                    let pressed_bg = colors.unselected_pressed_bg;
                    let pressed_fg = colors.unselected_hover_fg;

                    let mut el = root
                        .id("tab-pill-body")
                        .role(gpui_kit::Role::Tab)
                        .aria_label(a11y_label)
                        .aria_selected(active)
                        .relative()
                        .h(ui_rem(height))
                        .when_some(min_width, |d, w| d.min_w(ui_rem(w)))
                        .max_w(ui_rem(max_width))
                        .px(ui_rem(theme.metrics.tab_pill_px))
                        .rounded(ui_rem(theme.radius_sm))
                        .bg(bg)
                        .text_color(fg)
                        .border_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .gap(ui_rem(theme.metrics.tab_pill_gap))
                        .cursor_pointer()
                        .when(!animated_hover && !active, |d| {
                            d.hover(move |s| s.bg(hover_bg_target).text_color(hover_fg_target))
                        })
                        .when(show_focus_ring, |d| {
                            apply_inset_focus_ring(d, true, theme.radius_sm, &theme, theme.surface)
                        })
                        .when(active, |d| d.shadow(theme.control_shadow()))
                        .when_some(focus_handle, |d, fh| {
                            let key_select = on_select.clone();
                            let key_roving = on_roving_key;
                            d.track_focus(&fh)
                                .on_key_down(move |ev: &KeyDownEvent, window, cx| {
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
                                })
                        })
                        .active(move |s| {
                            let s = if active {
                                s
                            } else {
                                s.bg(pressed_bg).text_color(pressed_fg)
                            };
                            if allow_detent {
                                s.relative().top(ui_rem(0.5))
                            } else {
                                s
                            }
                        })
                        .when_some(on_select, |d, handler| {
                            d.on_click(move |_, window, cx| handler(window, cx))
                        });

                    // Subtle specular top rim when active
                    if clamped > 0.05 {
                        el = el.child(
                            div()
                                .absolute()
                                .top_0()
                                .left(ui_rem(6.0))
                                .right(ui_rem(6.0))
                                .h(ui_rem(1.0))
                                .bg(theme.specular_rim.alpha(theme.specular_rim.a * clamped)),
                        );
                    }

                    // Animated bottom accent underline bar
                    if clamped > 0.02 {
                        el = el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left(ui_rem(8.0))
                                .right(ui_rem(8.0))
                                .h(ui_rem(2.0))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .h_full()
                                        .w(relative(clamped))
                                        .rounded_full()
                                        .bg(theme.accent.alpha(clamped)),
                                ),
                        );
                    }

                    if let Some(dot_color) = status_color {
                        el = el.child(
                            StatusDot::new(dot_color)
                                .size(6.0)
                                .pulsing(dot_pulse_id.clone(), status_pulsing)
                                .motion(policy),
                        );
                    }

                    if let Some(ic) = icon {
                        el = el.child(render_svg_icon(ic, 13.0, icon_fg));
                    }

                    el = el.child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .whitespace_nowrap()
                            .truncate()
                            .text_size(ui_rem(11.5))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .child(title),
                    );

                    if let Some(b) = badge {
                        el = el.child(div().flex_shrink_0().child(b));
                    }

                    if let (Some(close_ic), Some(close_cb)) = (close_icon, on_close) {
                        let mut close_btn = IconButton::new(close_btn_id, close_ic, &theme)
                            .variant(ButtonVariant::Ghost)
                            .danger_hover(true)
                            .box_size(18.0)
                            .icon_size(11.0)
                            .radius(4.0)
                            .motion(policy)
                            .on_click(move |w, cx| close_cb(w, cx));
                        if let Some((tip, shortcut)) = close_tooltip {
                            close_btn = match shortcut {
                                Some(s) => close_btn.tooltip_with_shortcut(tip, s),
                                None => close_btn.tooltip(tip),
                            };
                        }
                        el = el.child(
                            div()
                                .flex_shrink_0()
                                .opacity(if active { 1.0 } else { hover_t })
                                .child(close_btn),
                        );
                    }

                    el
                });

                div().flex_shrink_0().child(tab_el)
            },
        )
        .channel(MotionChannel::Control);

        if self.animate_enter {
            div().flex_shrink_0().child(body).motion_enter(
                enter_id,
                &policy,
                TransitionPreset::TabEnter,
            )
        } else {
            body.into_any_element()
        }
    }
}

/// Compact uppercase/semibold navigation rail section header.
#[derive(IntoElement)]
pub struct NavGroupHeader {
    label: SharedString,
    theme: ComponentTheme,
}

impl NavGroupHeader {
    pub fn new(label: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            label: label.into(),
            theme: *theme,
        }
    }
}

impl RenderOnce for NavGroupHeader {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let m = self.theme.metrics;
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex_shrink_0()
            .px(ui_rem(m.nav_header_px))
            .pt(ui_rem(m.nav_header_pt))
            .pb(ui_rem(m.nav_header_pb))
            .text_size(ui_rem(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(self.theme.text_muted.alpha(0.85))
            .whitespace_nowrap()
            .truncate()
            .child(self.label)
    }
}

/// Sidebar / Preferences navigation rail item with an animated `3px` left accent indicator pill.
#[derive(IntoElement)]
pub struct NavRailItem {
    id: ElementId,
    label: SharedString,
    active: bool,
    disabled: bool,
    icon: Option<IconSource>,
    badge: Option<SharedString>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
    on_roving_key: Option<RovingKeyHandler>,
}

impl NavRailItem {
    pub fn new(
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        active: bool,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active,
            disabled: false,
            icon: None,
            badge: None,
            theme: *theme,
            motion: None,
            on_click: None,
            a11y: A11yProps::new().role(ComponentA11yRole::ListItem),
            focus_handle: None,
            on_roving_key: None,
        }
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn badge(mut self, badge: impl Into<SharedString>) -> Self {
        self.badge = Some(badge.into());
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

    pub fn on_click(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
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

impl FocusableControl for NavRailItem {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.label.clone());
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::ListItem);
        }
        if props.selected.is_none() {
            props.selected = Some(self.active);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for NavRailItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active = self.active;
        let disabled = self.disabled;
        let label = self.label;
        let icon = self.icon;
        let badge = self.badge;
        let on_click = self.on_click;
        let focus_handle = self.focus_handle;
        let on_roving_key = self.on_roving_key;
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let a11y_label = self.a11y.label.unwrap_or_else(|| label.clone());
        let allow_detent = !disabled && !policy.effective_reduced_motion();
        let animated_hover = hover_motion_is_animated(&policy);
        let colors = resolve_nav_rail_colors(&theme, disabled);
        let target = if active && !disabled { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.fast,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let base_bg = lerp_hsla(transparent_black(), colors.selected_bg, clamped);
                let base_fg = lerp_hsla(colors.unselected_fg, colors.selected_fg, clamped);
                let base_icon_fg =
                    lerp_hsla(colors.unselected_fg, colors.selected_icon_fg, clamped);
                let m = theme.metrics;
                let row_h = m.nav_item_h;
                let bar_h = lerp_f32(0.0, m.nav_item_bar_h, clamped);
                let hover_bg_target = lerp_hsla(
                    colors.unselected_hover_bg,
                    colors.selected_hover_bg,
                    clamped,
                );
                let hover_fg_target =
                    lerp_hsla(colors.unselected_hover_fg, colors.selected_fg, clamped);
                let hover_icon_target =
                    lerp_hsla(colors.unselected_hover_fg, colors.selected_icon_fg, clamped);

                let nav_el =
                    with_hover_motion("nav-rail-hover", !disabled, &policy, move |hover_t| {
                        let bg = lerp_hsla(base_bg, hover_bg_target, hover_t);
                        let fg = if disabled {
                            base_fg
                        } else {
                            lerp_hsla(base_fg, hover_fg_target, hover_t)
                        };
                        let icon_fg = if disabled {
                            base_icon_fg
                        } else {
                            lerp_hsla(base_icon_fg, hover_icon_target, hover_t)
                        };

                        let mut el = root
                            .id("nav-rail-body")
                            .role(gpui_kit::Role::ListItem)
                            .aria_label(a11y_label)
                            .aria_selected(active)
                            .relative()
                            .w_full()
                            .min_w(ui_rem(0.0))
                            .flex_shrink_0()
                            .h(ui_rem(row_h))
                            .pl(ui_rem(m.nav_item_pl))
                            .pr(ui_rem(m.nav_item_pr))
                            .rounded(ui_rem(theme.radius_sm))
                            .bg(bg)
                            .text_color(fg)
                            .when(!disabled && !animated_hover, |d| {
                                d.hover(move |s| s.bg(hover_bg_target).text_color(hover_fg_target))
                            })
                            .flex()
                            .items_center()
                            .gap(ui_rem(m.nav_item_gap))
                            .when(show_focus_ring, |d| {
                                apply_inset_focus_ring(
                                    d,
                                    true,
                                    theme.radius_sm,
                                    &theme,
                                    theme.surface,
                                )
                            });

                        // Animated left active accent bar
                        if clamped > 0.02 {
                            el = el.child(
                                div()
                                    .absolute()
                                    .left(ui_rem(2.0))
                                    .top(ui_rem((row_h - bar_h) * 0.5))
                                    .w(ui_rem(3.0))
                                    .h(ui_rem(bar_h))
                                    .rounded_full()
                                    .bg(theme.accent.alpha(clamped)),
                            );
                        }

                        if let Some(ic) = icon {
                            el = el.child(render_svg_icon(ic, 14.0, icon_fg));
                        }

                        el = el.child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .whitespace_nowrap()
                                .truncate()
                                .text_size(ui_rem(12.0))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .child(label),
                        );

                        if let Some(b) = badge {
                            el = el.child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(ui_rem(5.0))
                                    .py(ui_rem(1.0))
                                    .rounded(ui_rem(theme.radius_xs))
                                    .bg(theme.pill_bg)
                                    .text_size(ui_rem(10.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text_muted)
                                    .child(b),
                            );
                        }

                        if !disabled {
                            let key_click = on_click.clone();
                            let key_roving = on_roving_key;
                            el = el
                                .cursor_pointer()
                                .when_some(focus_handle, |d, fh| {
                                    d.track_focus(&fh).on_key_down(
                                        move |ev: &KeyDownEvent, window, cx| {
                                            if is_activation_key(&ev.keystroke) {
                                                cx.stop_propagation();
                                                if let Some(ref handler) = key_click {
                                                    handler(window, cx);
                                                }
                                            } else if let Some(dir) = roving_direction_for_key(
                                                &ev.keystroke,
                                                RovingOrientation::Vertical,
                                            ) && let Some(ref handler) = key_roving
                                            {
                                                cx.stop_propagation();
                                                handler(dir, window, cx);
                                            }
                                        },
                                    )
                                })
                                .active(move |s| {
                                    if allow_detent {
                                        s.relative().top(ui_rem(0.5))
                                    } else {
                                        s
                                    }
                                })
                                .when_some(on_click, |d, handler| {
                                    d.on_click(move |_, window, cx| handler(window, cx))
                                });
                        }

                        el
                    });

                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .flex_shrink_0()
                    .child(nav_el)
            },
        )
        .channel(MotionChannel::Control)
    }
}

/// Step metadata item passed to [`Stepper`].
pub struct StepItem {
    pub label: SharedString,
    pub completed: bool,
    pub disabled: bool,
}

impl StepItem {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
            completed: false,
            disabled: false,
        }
    }

    pub fn completed(mut self, completed: bool) -> Self {
        self.completed = completed;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Multi-step horizontal wizard progress header with GPU-scaled checkmark pop-in and
/// smoothly sweeping connector fill bars (ideal for OOBE and multi-step dialogs).
#[derive(IntoElement)]
pub struct Stepper {
    id: ElementId,
    steps: Vec<StepItem>,
    active_index: usize,
    check_icon: IconSource,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_step_click: Option<IndexClickHandler>,
}

impl Stepper {
    pub fn new(
        id: impl Into<ElementId>,
        steps: Vec<StepItem>,
        active_index: usize,
        check_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            steps,
            active_index,
            check_icon: check_icon.into(),
            theme: *theme,
            motion: None,
            on_step_click: None,
        }
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_step_click(
        mut self,
        handler: impl Fn(usize, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_step_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for Stepper {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.steps.len();
        if count == 0 {
            return div().into_any_element();
        }
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active_idx = self.active_index.min(count - 1);
        let check_icon = self.check_icon;
        let on_step_click = self.on_step_click;

        let mut row = div()
            .id(self.id)
            .role(gpui_kit::Role::List)
            .w_full()
            .flex()
            .items_center()
            .gap(ui_rem(6.0));

        for (idx, step) in self.steps.into_iter().enumerate() {
            let is_active = idx == active_idx;
            let is_completed = step.completed || idx < active_idx;
            let num_label = SharedString::from(format!("{}", idx + 1));
            let check_ic = check_icon.clone();

            let badge_target = if is_completed {
                1.0
            } else if is_active {
                0.5
            } else {
                0.0
            };

            let circle = with_motion_value(
                ("step-badge", idx),
                div(),
                badge_target,
                &policy,
                SpringPreset::Bouncy,
                MotionTokens::DEFAULT.fast,
                move |wrap, t| {
                    let clamped = t.clamp(0.0, 1.0);
                    let completed_t = ((clamped - 0.5) * 2.0).clamp(0.0, 1.0);
                    let active_or_done = (clamped * 2.0).clamp(0.0, 1.0);

                    let bg = if is_completed {
                        lerp_hsla(theme.accent_subtle, theme.accent, completed_t)
                    } else {
                        lerp_hsla(theme.control_bg, theme.accent_subtle, active_or_done)
                    };
                    let border = lerp_hsla(theme.border_subtle, theme.accent, active_or_done);

                    let inner = if is_completed && completed_t > 0.05 {
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                Icon::new(check_ic, 11.0, theme.accent_fg)
                                    .scale(lerp_f32(0.55, 1.0, t.clamp(0.5, 1.1) * 2.0 - 1.0))
                                    .alpha(completed_t),
                            )
                            .into_any_element()
                    } else {
                        div()
                            .text_size(ui_rem(10.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_active {
                                theme.accent
                            } else {
                                theme.text_muted
                            })
                            .child(num_label)
                            .into_any_element()
                    };

                    wrap.w(ui_rem(20.0))
                        .h(ui_rem(20.0))
                        .flex_shrink_0()
                        .rounded_full()
                        .bg(bg)
                        .border_1()
                        .border_color(border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(inner)
                },
            )
            .channel(MotionChannel::Control);

            let label_color = if step.disabled {
                theme.disabled_text()
            } else if is_active {
                theme.text
            } else if is_completed {
                theme.text.alpha(0.85)
            } else {
                theme.text_muted
            };

            let clickable = !step.disabled && on_step_click.is_some();
            let step_cb = on_step_click.clone();
            let step_label = step.label;
            let step_btn = with_hover_motion(
                ("step-item-hover", idx),
                clickable,
                &policy,
                move |hover_t| {
                    let bg = lerp_hsla(transparent_black(), theme.control_hover, hover_t);
                    let mut el = div()
                        .id(("step-item", idx))
                        .role(gpui_kit::Role::ListItem)
                        .aria_position_in_set(idx + 1)
                        .aria_size_of_set(count)
                        .flex_shrink_0()
                        .px(ui_rem(4.0))
                        .py(ui_rem(2.0))
                        .rounded(ui_rem(theme.radius_sm))
                        .bg(bg)
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(circle)
                        .child(
                            div()
                                .whitespace_nowrap()
                                .text_size(ui_rem(11.5))
                                .font_weight(if is_active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(label_color)
                                .child(step_label),
                        );

                    if clickable && let Some(ref handler) = step_cb {
                        let cb = Rc::clone(handler);
                        el = el
                            .cursor_pointer()
                            .on_click(move |_, window, cx| cb(idx, window, cx));
                    }

                    el
                },
            );

            row = row.child(step_btn);

            if idx + 1 < count {
                let conn_target = if idx < active_idx { 1.0 } else { 0.0 };
                let connector = with_motion_value(
                    ("step-conn", idx),
                    div(),
                    conn_target,
                    &policy,
                    SpringPreset::Smooth,
                    MotionTokens::DEFAULT.normal,
                    move |bar, fill_t| {
                        bar.flex_1()
                            .min_w(ui_rem(12.0))
                            .h(ui_rem(2.0))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(theme.border_divider)
                            .child(
                                div()
                                    .h_full()
                                    .w(relative(fill_t.clamp(0.0, 1.0)))
                                    .rounded_full()
                                    .bg(theme.accent),
                            )
                    },
                )
                .channel(MotionChannel::Page);
                row = row.child(connector);
            }
        }

        row.into_any_element()
    }
}

/// Morphing step progress dots (`6px` circle ↔ `20px` accent capsule) with spring interpolation.
#[derive(IntoElement)]
pub struct StepDots {
    id: ElementId,
    count: usize,
    active_index: usize,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_select: Option<IndexClickHandler>,
}

impl StepDots {
    pub fn new(
        id: impl Into<ElementId>,
        count: usize,
        active_index: usize,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            count,
            active_index,
            theme: *theme,
            motion: None,
            on_select: None,
        }
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_select(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for StepDots {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.count == 0 {
            return div().into_any_element();
        }
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let active_idx = self.active_index.min(self.count - 1);
        let on_select = self.on_select;

        let mut row = div().id(self.id).flex().items_center().gap(ui_rem(2.0));
        for idx in 0..self.count {
            let target = if idx == active_idx { 1.0 } else { 0.0 };
            let on_click = on_select.clone();
            let dot = with_motion_value(
                ("step-dot", idx),
                div(),
                target,
                &policy,
                SpringPreset::Snappy,
                MotionTokens::DEFAULT.fast,
                move |wrap, t| {
                    let clamped = t.clamp(0.0, 1.0);
                    let width = lerp_f32(6.0, 20.0, clamped);
                    let bg = lerp_hsla(theme.border_overlay, theme.accent, clamped);
                    let pill = div().w(ui_rem(width)).h(ui_rem(6.0)).rounded_full().bg(bg);
                    let mut hit = wrap
                        .id("dot-pill")
                        .h(ui_rem(18.0))
                        .px(ui_rem(2.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(pill);
                    if let Some(cb) = on_click {
                        hit = hit
                            .cursor_pointer()
                            .on_click(move |_, window, cx| cb(idx, window, cx));
                    }
                    div().flex_shrink_0().child(hit)
                },
            )
            .channel(MotionChannel::Control);
            row = row.child(dot);
        }

        row.into_any_element()
    }
}

/// Interactive breadcrumb navigation bar with chevron separators.
#[derive(IntoElement)]
pub struct BreadcrumbBar {
    id: ElementId,
    items: Vec<SharedString>,
    separator_icon: IconSource,
    segment_max_width: Option<f32>,
    clip: bool,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_click: Option<IndexClickHandler>,
}

impl BreadcrumbBar {
    pub fn new(
        id: impl Into<ElementId>,
        items: Vec<SharedString>,
        separator_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            items,
            separator_icon: separator_icon.into(),
            segment_max_width: None,
            clip: true,
            theme: *theme,
            motion: None,
            on_click: None,
        }
    }

    /// Limits individual breadcrumb segment widths with clean ellipsis truncation.
    pub fn segment_max_width(mut self, width_px: f32) -> Self {
        self.segment_max_width = Some(width_px);
        self
    }

    /// Disables internal `overflow_hidden()` when placed inside a horizontally scrollable parent.
    pub fn scroll_safe(mut self) -> Self {
        self.clip = false;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for BreadcrumbBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let _policy = resolve_motion(self.motion, cx);
        let _sep = self.separator_icon;
        let seg_max_w = self.segment_max_width;
        let theme = self.theme;
        let count = self.items.len();
        let on_click = self.on_click;
        let mut bar = Breadcrumb::new()
            .id(self.id)
            .min_w(ui_rem(0.0))
            .items_center()
            .gap(ui_rem(3.0))
            .text_size(ui_rem(11.5))
            .text_color(theme.text_muted)
            .when(self.clip, Styled::overflow_hidden);

        for (idx, item) in self.items.into_iter().enumerate() {
            let is_last = idx + 1 == count;
            let mut crumb = BreadcrumbItem::new(item)
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(ui_rem(4.0))
                .py(ui_rem(2.0))
                .rounded(ui_rem(theme.radius_xs))
                .text_size(ui_rem(11.5))
                .font_weight(if is_last {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if is_last {
                    theme.text
                } else {
                    theme.text_muted
                })
                .when_some(seg_max_w, |d, w| {
                    d.max_w(ui_rem(w)).overflow_hidden().truncate()
                });
            if !is_last && let Some(ref handler) = on_click {
                let cb = Rc::clone(handler);
                crumb = crumb.on_click(move |_ev, window, cx| cb(idx, window, cx));
            }
            bar = bar.child(crumb);
        }
        bar
    }
}
