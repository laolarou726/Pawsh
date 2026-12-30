//! Floating overlay, drawer, collapsible disclosure, and list row components:
//!
//! - [`Modal`]: Z5 blocking sheet with backdrop scrim fade + zero-reflow [`PrepaintMotionElement`]
//!   entrance/exit choreography (supports both stateless mount enter and stateful [`PresencePhase`]).
//! - [`Popover`]: Z4 floating popover with directional [`PopoverEdge`] slide+fade.
//! - [`Tooltip`] & [`TooltipView`]: lightweight floating hint view ready for GPUI `.tooltip(...)`.
//! - [`Toast`]: semantic transient notification banner with optional countdown progress bar.
//! - [`DrawerContainer`]: docked left/right clipping drawer translating full-width inner content
//!   via `PrepaintMotionElement` with **zero inner text reflow**.
//! - [`CollapsibleSection`]: GPU-rotated chevron (`0° ↔ 90°`) + smooth body fade reveal.
//! - [`ListRow`]: interactive row for command palettes, session lists, and menus.

use crate::a11y::{
    A11yProps, ComponentA11yRole, FocusableControl, RovingDirection, RovingKeyHandler,
    RovingOrientation, apply_inset_focus_ring, is_activation_key, is_escape_key,
    roving_direction_for_key,
};
use crate::acrylic::{AcrylicBackdrop, AcrylicSurfaceKind, BackdropQualityTier};
use crate::button::{Button, ButtonVariant, IconButton};
use crate::density::DensityMetrics;
use crate::icon::{Icon, IconSource, render_svg_icon};
use crate::scale::{BASE_UI_REM_PX, ViewportScaleMetrics, ui_rem};
use crate::surface::ProgressBar;
use crate::tokens::{
    ClickHandler, ComponentTheme, ControlSize, Tone, WhenExt, element_group_name, resolve_motion,
};
use gpui_kit::{
    AnyElement, AnyView, App, AppContext, Context, ElementId, FocusHandle, FontWeight, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, point, px, transparent_black,
};
use pawsh_motion::{
    MotionChannel, MotionExt, MotionPolicy, MotionTokens, PopoverEdge, PrepaintMotionElement,
    PresencePhase, SmoothScrollExt, SpringPreset, TransitionPreset, lerp_hsla, with_hover_motion,
    with_motion_value,
};
use std::rc::Rc;

/// Centered Z5 modal sheet with dimmed scrim, specular top rim, policy-aware shadow, optional
/// header/footer, and zero-reflow enter/exit choreography.
#[derive(IntoElement)]
pub struct Modal {
    id: ElementId,
    width: Option<f32>,
    max_width: f32,
    max_height: Option<f32>,
    scrollable: bool,
    title: Option<SharedString>,
    subtitle: Option<SharedString>,
    icon: Option<IconSource>,
    close_icon: Option<IconSource>,
    close_tooltip: Option<SharedString>,
    footer: Option<AnyElement>,
    presence: Option<(PresencePhase, f32)>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_dismiss: Option<ClickHandler>,
    children: Vec<AnyElement>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
    dismiss_on_escape: bool,
    interactive: bool,
}

impl Modal {
    pub fn new(id: impl Into<ElementId>, theme: &ComponentTheme) -> Self {
        Self {
            id: id.into(),
            width: None,
            max_width: 520.0,
            max_height: None,
            scrollable: false,
            title: None,
            subtitle: None,
            icon: None,
            close_icon: None,
            close_tooltip: None,
            footer: None,
            presence: None,
            theme: *theme,
            motion: None,
            on_dismiss: None,
            children: Vec::new(),
            a11y: A11yProps::new().role(ComponentA11yRole::Dialog).modal(true),
            focus_handle: None,
            dismiss_on_escape: true,
            interactive: true,
        }
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width = Some(width_px);
        self
    }

    pub fn max_width(mut self, width_px: f32) -> Self {
        self.max_width = width_px;
        self
    }

    pub fn max_height(mut self, height_px: f32) -> Self {
        self.max_height = Some(height_px);
        self
    }

    /// Enables vertical scrolling inside the modal body when constrained by `max_height` or short viewports.
    pub fn scrollable(mut self, scrollable: bool) -> Self {
        self.scrollable = scrollable;
        self
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn close_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.close_icon = Some(icon.into());
        self
    }

    pub fn close_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.close_tooltip = Some(tooltip.into());
        self
    }

    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_any_element());
        self
    }

    /// Drives both enter and exit choreography from a [`pawsh_motion::PresenceController`].
    /// While [`PresencePhase::Exiting`], dismiss clicks are ignored so the exit completes cleanly.
    pub fn presence(mut self, phase: PresencePhase, progress: f32) -> Self {
        self.presence = Some((phase, progress));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    pub fn a11y_label(mut self, label: impl Into<SharedString>) -> Self {
        self.a11y.label = Some(label.into());
        self
    }

    pub fn a11y_description(mut self, description: impl Into<SharedString>) -> Self {
        self.a11y.description = Some(description.into());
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

    pub fn dismiss_on_escape(mut self, dismiss: bool) -> Self {
        self.dismiss_on_escape = dismiss;
        self
    }

    /// Controls whether the modal occludes hitboxes behind it and intercepts pointer events.
    /// Defaults to `true`; automatically disabled while [`PresencePhase::Exiting`].
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }
}

impl FocusableControl for Modal {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label.clone_from(&self.title);
        }
        if props.description.is_none() {
            props.description.clone_from(&self.subtitle);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::Dialog);
        }
        props.modal = true;
        props
    }
}

impl ParentElement for Modal {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Modal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some((PresencePhase::Hidden, _)) = self.presence {
            return div().into_any_element();
        }

        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let exiting = matches!(self.presence, Some((PresencePhase::Exiting, _)));
        let interactive = self.interactive && !exiting;
        let dismiss_for_header = self.on_dismiss.clone();
        let dismiss_for_escape = self.on_dismiss.clone();
        let trap_id = element_group_name("modal-trap", &self.id);
        let modal_focus_trap = self.focus_handle.clone();
        let show_focus_ring = self.a11y.focus_ring
            || self
                .focus_handle
                .as_ref()
                .is_some_and(|fh| fh.is_focused(window));
        let card_shadows = self.theme.modal_shadow(&policy);

        let metrics = ViewportScaleMetrics::from_window(window);
        let card_max_h = match self.max_height {
            Some(h) => Some(metrics.clamp_height_rems(h, 0.0, h, 40.0, 0.0)),
            None if metrics.has_valid_height() => {
                Some(metrics.clamp_height_rems(f32::MAX, 0.0, f32::MAX, 40.0, 0.0))
            }
            None => None,
        };

        let modal_aria_label = self.a11y.label.clone().or_else(|| self.title.clone());
        let mut card = div()
            .id("modal-card")
            .role(gpui_kit::Role::Dialog)
            .when_some(modal_aria_label, StatefulInteractiveElement::aria_label)
            .debug_selector(|| "pawsh-modal-card".to_string())
            .relative()
            .w_full()
            .min_w(ui_rem(0.0))
            .max_w(ui_rem(self.width.unwrap_or(self.max_width)))
            .when_some(card_max_h, Styled::max_h)
            .when(card_max_h.is_none(), Styled::max_h_full)
            .rounded(ui_rem(self.theme.radius_lg))
            .overflow_hidden()
            .when(!self.theme.acrylic_blur, |d| d.bg(self.theme.modal_bg))
            .border_1()
            .border_color(self.theme.border_overlay)
            .shadow(card_shadows)
            .when(show_focus_ring, |d| {
                apply_inset_focus_ring(
                    d,
                    true,
                    self.theme.radius_lg,
                    &self.theme,
                    self.theme.modal_bg,
                )
            })
            .flex()
            .flex_col()
            .when_some(self.focus_handle, |d, fh| {
                let allow_esc = self.dismiss_on_escape && interactive;
                d.track_focus(&fh)
                    .on_key_down(move |ev: &KeyDownEvent, window, cx| {
                        if allow_esc && is_escape_key(&ev.keystroke) {
                            cx.stop_propagation();
                            if let Some(ref cb) = dismiss_for_escape {
                                cb(window, cx);
                            }
                        }
                    })
            })
            .when(interactive, |d| {
                d.occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .child(
                AcrylicBackdrop::new(
                    AcrylicSurfaceKind::FloatingModal,
                    self.theme.modal_bg,
                    &self.theme,
                )
                .quality_tier(BackdropQualityTier::from_policy(
                    &policy,
                    self.theme.high_contrast,
                ))
                .radius(self.theme.radius_lg),
            );

        // Subtle specular top rim (AcrylicBackdrop already paints one when acrylic_blur is on)
        if !self.theme.acrylic_blur {
            card = card.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(ui_rem(1.0))
                    .bg(self.theme.specular_rim),
            );
        }

        // Optional header
        if self.title.is_some() || self.close_icon.is_some() {
            let mut header_left = div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .gap(ui_rem(8.0));
            if let Some(ic) = self.icon {
                header_left = header_left.child(render_svg_icon(ic, 17.0, self.theme.accent));
            }
            let mut title_col = div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0));
            if let Some(title) = self.title {
                title_col = title_col.child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .text_size(ui_rem(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(self.theme.text)
                        .truncate()
                        .child(title),
                );
            }
            if let Some(sub) = self.subtitle {
                title_col = title_col.child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .text_size(ui_rem(11.5))
                        .text_color(self.theme.text_muted)
                        .truncate()
                        .child(sub),
                );
            }
            header_left = header_left.child(title_col);

            let m = self.theme.metrics;
            let mut header = div()
                .w_full()
                .flex_shrink_0()
                .px(ui_rem(m.modal_header_px))
                .py(ui_rem(m.modal_header_py))
                .border_b_1()
                .border_color(self.theme.border_divider)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(header_left);

            if let Some(close_ic) = self.close_icon {
                let close_btn_id = element_group_name("modal-close", &self.id);
                let mut close_btn = IconButton::new(close_btn_id, close_ic, &self.theme)
                    .variant(ButtonVariant::Ghost)
                    .box_size(m.modal_close_box)
                    .icon_size(14.0)
                    .disabled(!interactive)
                    .motion(policy);
                if let Some(tip) = self.close_tooltip {
                    close_btn = close_btn.a11y_label(tip.clone()).tooltip(tip);
                } else {
                    close_btn = close_btn.a11y_label("Close");
                }
                if let Some(cb) = dismiss_for_header {
                    close_btn = close_btn.on_click(move |w, cx| cb(w, cx));
                }
                header = header.child(close_btn);
            }
            card = card.child(header);
        }

        let m = self.theme.metrics;

        // Body
        let body = div()
            .id("modal-body")
            .flex_1()
            .min_h(ui_rem(0.0))
            .min_w(ui_rem(0.0))
            .px(ui_rem(m.modal_body_px))
            .py(ui_rem(m.modal_body_py))
            .flex()
            .flex_col()
            .gap(ui_rem(m.modal_body_gap))
            .children(self.children);
        let body_el: AnyElement = if self.scrollable {
            body.overflow_y_scroll().smooth_scroll().into_any_element()
        } else {
            body.into_any_element()
        };
        card = card.child(body_el);

        // Optional footer
        if let Some(footer) = self.footer {
            card = card.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(ui_rem(m.modal_footer_px))
                    .py(ui_rem(m.modal_footer_py))
                    .border_t_1()
                    .border_color(self.theme.border_divider)
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(ui_rem(8.0))
                    .child(footer),
            );
        }

        let (scrim_alpha, card_el): (f32, AnyElement) = if let Some(ref fh) = modal_focus_trap {
            use gpui_kit::base::FocusTrapElement as _;
            apply_modal_motion(
                card.focus_trap(trap_id, fh),
                self.id.clone(),
                self.presence,
                &policy,
            )
        } else {
            apply_modal_motion(card, self.id.clone(), self.presence, &policy)
        };

        let mut backdrop = div()
            .id(self.id)
            .absolute()
            .inset_0()
            .bg(self.theme.scrim.alpha(self.theme.scrim.a * scrim_alpha))
            .flex()
            .items_center()
            .justify_center()
            .p(ui_rem(20.0))
            .child(card_el);

        if interactive {
            backdrop = backdrop
                .occlude()
                .cursor_default()
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .on_scroll(|_, _, cx| cx.stop_propagation());
            if let Some(dismiss_cb) = self.on_dismiss {
                backdrop = backdrop.on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    dismiss_cb(window, cx);
                });
            } else {
                backdrop =
                    backdrop.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            }
        }

        backdrop.into_any_element()
    }
}

fn apply_modal_motion<E: Styled + IntoElement + 'static>(
    card: E,
    id: ElementId,
    presence: Option<(PresencePhase, f32)>,
    policy: &MotionPolicy,
) -> (f32, AnyElement) {
    if let Some((_phase, progress)) = presence {
        let p = progress.clamp(0.0, 1.0);
        let travel_y = if policy.should_animate_overlay() && policy.page_slide_motion {
            MotionTokens::DEFAULT.slide_md * (1.0 - p)
        } else {
            0.0
        };
        let el = PrepaintMotionElement::new(card.opacity(p), point(px(0.0), px(travel_y)), false)
            .into_any_element();
        (p, el)
    } else {
        let el = card.motion_enter(id, policy, TransitionPreset::ModalEnter);
        (1.0, el)
    }
}

/// Edge-anchored Z4 floating popover with zero-reflow directional slide+fade animation.
#[derive(IntoElement)]
pub struct Popover {
    id: ElementId,
    edge: PopoverEdge,
    width: Option<f32>,
    max_height: Option<f32>,
    padding: Option<f32>,
    presence: Option<(PresencePhase, f32)>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    interactive: bool,
    children: Vec<AnyElement>,
}

impl Popover {
    pub fn new(id: impl Into<ElementId>, theme: &ComponentTheme) -> Self {
        Self {
            id: id.into(),
            edge: PopoverEdge::Bottom,
            width: None,
            max_height: None,
            padding: None,
            presence: None,
            theme: *theme,
            motion: None,
            interactive: true,
            children: Vec::new(),
        }
    }

    pub fn edge(mut self, edge: PopoverEdge) -> Self {
        self.edge = edge;
        self
    }

    pub fn width(mut self, width_px: f32) -> Self {
        self.width = Some(width_px);
        self
    }

    pub fn max_height(mut self, height_px: f32) -> Self {
        self.max_height = Some(height_px);
        self
    }

    pub fn padding(mut self, padding_px: f32) -> Self {
        self.padding = Some(padding_px);
        self
    }

    pub fn presence(mut self, phase: PresencePhase, progress: f32) -> Self {
        self.presence = Some((phase, progress));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    /// Controls whether the popover occludes hitboxes behind it and intercepts pointer events.
    /// Defaults to `true`; automatically disabled while [`PresencePhase::Exiting`].
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }
}

impl ParentElement for Popover {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for Popover {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some((PresencePhase::Hidden, _)) = self.presence {
            return div().into_any_element();
        }

        let policy = resolve_motion(self.motion, cx);
        let exiting = matches!(self.presence, Some((PresencePhase::Exiting, _)));
        let interactive = self.interactive && !exiting;
        let metrics = ViewportScaleMetrics::from_window(window);
        let clamped_w = self
            .width
            .map(|w| metrics.clamp_width_rems(w, 0.0, w, 16.0));
        let clamped_max_h = match self.max_height {
            Some(h) => Some(metrics.clamp_height_rems(h, 0.0, h, 0.0, 16.0)),
            None if metrics.has_valid_height() => {
                Some(metrics.clamp_height_rems(f32::MAX, 0.0, f32::MAX, 0.0, 16.0))
            }
            None => None,
        };
        let m = self.theme.metrics;
        let effective_pad = self
            .padding
            .map_or(m.popover_pad, |p| m.scale_custom_pad(p, 5.0));
        let panel = div()
            .id("popover-surface")
            .debug_selector(|| "pawsh-popover-card".to_string())
            .relative()
            .when_some(clamped_w, |d, w| d.w(w).max_w_full())
            .when_some(clamped_max_h, Styled::max_h)
            .p(ui_rem(effective_pad))
            .rounded(ui_rem(self.theme.radius_md))
            .overflow_hidden()
            .when(!self.theme.acrylic_blur, |d| d.bg(self.theme.popover_bg))
            .border_1()
            .border_color(self.theme.border_overlay)
            .shadow(self.theme.popover_shadow(&policy))
            .flex()
            .flex_col()
            .gap(ui_rem(m.popover_gap))
            .when(interactive, |d| {
                d.occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .child(
                AcrylicBackdrop::new(
                    AcrylicSurfaceKind::FloatingPopover,
                    self.theme.popover_bg,
                    &self.theme,
                )
                .quality_tier(BackdropQualityTier::from_policy(
                    &policy,
                    self.theme.high_contrast,
                ))
                .radius(self.theme.radius_md),
            )
            .children(self.children);

        if let Some((_phase, progress)) = self.presence {
            let p = progress.clamp(0.0, 1.0);
            let travel = if policy.should_animate_overlay() && policy.page_slide_motion {
                MotionTokens::DEFAULT.slide_sm
            } else {
                0.0
            };
            let (dx, dy) = self.edge.enter_offset(travel);
            let inv = 1.0 - p;
            PrepaintMotionElement::new(panel.opacity(p), point(px(dx * inv), px(dy * inv)), false)
                .into_any_element()
        } else {
            panel.motion_enter(
                self.id,
                &policy,
                TransitionPreset::PopoverEnter { edge: self.edge },
            )
        }
    }
}

/// Compact floating tooltip element with optional keyboard shortcut pill.
#[derive(IntoElement)]
pub struct Tooltip {
    text: SharedString,
    shortcut: Option<SharedString>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
}

impl Tooltip {
    pub fn new(text: impl Into<SharedString>, theme: &ComponentTheme) -> Self {
        Self {
            text: text.into(),
            shortcut: None,
            theme: *theme,
            motion: None,
        }
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl RenderOnce for Tooltip {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let mut pill = div()
            .relative()
            .overflow_hidden()
            .px(ui_rem(8.0))
            .py(ui_rem(5.0))
            .rounded(ui_rem(self.theme.radius_sm))
            .when(!self.theme.acrylic_blur, |d| d.bg(self.theme.popover_bg))
            .border_1()
            .border_color(self.theme.border_overlay)
            .shadow(self.theme.popover_shadow(&policy))
            .flex()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                AcrylicBackdrop::new(
                    AcrylicSurfaceKind::FloatingPopover,
                    self.theme.popover_bg,
                    &self.theme,
                )
                .quality_tier(BackdropQualityTier::from_policy(
                    &policy,
                    self.theme.high_contrast,
                ))
                .radius(self.theme.radius_sm),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_size(ui_rem(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.theme.text)
                    .child(self.text),
            );

        if let Some(key) = self.shortcut {
            pill = pill.child(
                gpui_kit::component::kbd::Kbd::label(key)
                    .px(ui_rem(4.5))
                    .py(ui_rem(1.0))
                    .rounded(ui_rem(self.theme.radius_xs))
                    .bg(self.theme.pill_bg)
                    .border_1()
                    .border_color(self.theme.border_subtle)
                    .whitespace_nowrap()
                    .text_size(ui_rem(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(self.theme.text_muted),
            );
        }

        pill.motion_enter(
            "component-tooltip",
            &policy,
            TransitionPreset::PopoverEnter {
                edge: PopoverEdge::Top,
            },
        )
    }
}

/// Ready-to-use GPUI [`Render`] view wrapper around [`Tooltip`] for `.tooltip(|_, cx| ...)`.
pub struct TooltipView {
    text: SharedString,
    shortcut: Option<SharedString>,
    theme: ComponentTheme,
    policy: MotionPolicy,
}

impl TooltipView {
    pub fn new(
        text: impl Into<SharedString>,
        shortcut: Option<SharedString>,
        theme: &ComponentTheme,
        policy: MotionPolicy,
    ) -> Self {
        Self {
            text: text.into(),
            shortcut,
            theme: *theme,
            policy,
        }
    }

    /// Returns a reusable `.tooltip(...)` closure rendering a themed, motion-aware tooltip.
    pub fn for_text(
        text: impl Into<SharedString>,
        theme: &ComponentTheme,
        policy: MotionPolicy,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        let theme = *theme;
        move |_window, cx| {
            let p = resolve_motion(Some(policy), cx);
            cx.new(|_| Self::new(text.clone(), None, &theme, p)).into()
        }
    }

    /// Returns a reusable `.tooltip(...)` closure rendering a tooltip with a shortcut pill.
    pub fn for_shortcut(
        text: impl Into<SharedString>,
        shortcut: impl Into<SharedString>,
        theme: &ComponentTheme,
        policy: MotionPolicy,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let text = text.into();
        let shortcut = shortcut.into();
        let theme = *theme;
        move |_window, cx| {
            let p = resolve_motion(Some(policy), cx);
            cx.new(|_| Self::new(text.clone(), Some(shortcut.clone()), &theme, p))
                .into()
        }
    }
}

impl Render for TooltipView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let mut tip = Tooltip::new(self.text.clone(), &self.theme).motion(self.policy);
        if let Some(ref key) = self.shortcut {
            tip = tip.shortcut(key.clone());
        }
        tip
    }
}

/// Floating transient notification toast with semantic tone, optional countdown bar, and
/// zero-reflow enter/exit choreography.
#[derive(IntoElement)]
pub struct Toast {
    id: ElementId,
    title: Option<SharedString>,
    message: SharedString,
    tone: Tone,
    full_width: bool,
    icon: Option<IconSource>,
    action: Option<(SharedString, ClickHandler)>,
    close_icon: Option<IconSource>,
    dismiss_tooltip: Option<SharedString>,
    progress: Option<f32>,
    presence: Option<(PresencePhase, f32)>,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    interactive: bool,
    on_dismiss: Option<ClickHandler>,
}

impl Toast {
    pub fn new(
        id: impl Into<ElementId>,
        message: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: None,
            message: message.into(),
            tone: Tone::Neutral,
            full_width: false,
            icon: None,
            action: None,
            close_icon: None,
            dismiss_tooltip: None,
            progress: None,
            presence: None,
            theme: *theme,
            motion: None,
            interactive: true,
            on_dismiss: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Expands the toast to `100%` of its parent stack width (matching sibling transfer cards).
    pub fn full_width(mut self, full_width: bool) -> Self {
        self.full_width = full_width;
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Adds a compact inline action CTA button inside the toast.
    pub fn action(
        mut self,
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        self.action = Some((label.into(), Rc::new(handler)));
        self
    }

    pub fn close_icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.close_icon = Some(icon.into());
        self
    }

    pub fn dismiss_tooltip(mut self, tooltip: impl Into<SharedString>) -> Self {
        self.dismiss_tooltip = Some(tooltip.into());
        self
    }

    pub fn progress(mut self, progress: f32) -> Self {
        self.progress = Some(progress);
        self
    }

    pub fn presence(mut self, phase: PresencePhase, progress: f32) -> Self {
        self.presence = Some((phase, progress));
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_dismiss(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_dismiss = Some(Rc::new(handler));
        self
    }

    /// Controls whether the toast occludes hitboxes behind it and intercepts pointer events.
    /// Defaults to `true`; automatically disabled while [`PresencePhase::Exiting`].
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }
}

impl RenderOnce for Toast {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some((PresencePhase::Hidden, _)) = self.presence {
            return div().into_any_element();
        }
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        let exiting = matches!(self.presence, Some((PresencePhase::Exiting, _)));
        let interactive = self.interactive && !exiting;
        let (_tint, accent_fg, border) = self.theme.tone_colors(self.tone);
        let border_color = match self.tone {
            Tone::Neutral => self.theme.border_overlay,
            _ => border,
        };

        let mut text_col = div()
            .flex_1()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(2.0));
        if let Some(title) = self.title {
            text_col = text_col.child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(self.theme.text)
                    .child(title),
            );
        }
        text_col = text_col.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.5))
                .text_color(self.theme.text_muted)
                .child(self.message),
        );

        let mut body_row = div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .items_center()
            .gap(ui_rem(8.0))
            .when_some(self.icon, |d, ic| {
                d.child(render_svg_icon(ic, 15.0, accent_fg))
            })
            .child(text_col);

        if let Some((action_label, action_cb)) = self.action {
            let action_btn_id = element_group_name("toast-action", &self.id);
            body_row = body_row.child(
                Button::new(action_btn_id, action_label, &self.theme)
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Xs)
                    .motion(policy)
                    .on_click(move |w, cx| action_cb(w, cx)),
            );
        }

        if let (Some(close_ic), Some(cb)) = (self.close_icon, self.on_dismiss) {
            let dismiss_btn_id = element_group_name("toast-dismiss", &self.id);
            let mut dismiss_btn = IconButton::new(dismiss_btn_id, close_ic, &self.theme)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(policy)
                .on_click(move |w, cx| cb(w, cx));
            if let Some(tip) = self.dismiss_tooltip {
                dismiss_btn = dismiss_btn.tooltip(tip);
            }
            body_row = body_row.child(dismiss_btn);
        }

        let mut card = div()
            .id(element_group_name("toast-card", &self.id))
            .role(gpui_kit::Role::Alert)
            .relative()
            .overflow_hidden()
            .when(self.full_width, |d| d.w_full().min_w(ui_rem(0.0)))
            .when(!self.full_width, |d| {
                d.min_w(ui_rem(220.0)).max_w(ui_rem(360.0))
            })
            .px(ui_rem(12.0))
            .py(ui_rem(9.0))
            .rounded(ui_rem(self.theme.radius_md))
            .when(!self.theme.acrylic_blur, |d| d.bg(self.theme.popover_bg))
            .border_1()
            .border_color(border_color)
            .shadow(self.theme.popover_shadow(&policy))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .when(interactive, |d| {
                d.occlude()
                    .cursor_default()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .on_scroll(|_, _, cx| cx.stop_propagation())
            })
            .child(
                AcrylicBackdrop::new(
                    AcrylicSurfaceKind::FloatingPopover,
                    self.theme.popover_bg,
                    &self.theme,
                )
                .quality_tier(BackdropQualityTier::from_policy(
                    &policy,
                    self.theme.high_contrast,
                ))
                .radius(self.theme.radius_md),
            )
            .child(body_row);

        if let Some(prog) = self.progress {
            card = card.child(
                ProgressBar::new("toast-progress", prog, &self.theme)
                    .height(3.0)
                    .tone(self.tone)
                    .motion(policy),
            );
        }

        if let Some((_phase, progress)) = self.presence {
            let p = progress.clamp(0.0, 1.0);
            let dy = if policy.should_animate_overlay() && policy.page_slide_motion {
                MotionTokens::DEFAULT.slide_md * (1.0 - p)
            } else {
                0.0
            };
            PrepaintMotionElement::new(card.opacity(p), point(px(0.0), px(dy)), false)
                .into_any_element()
        } else {
            card.motion_enter(self.id, &policy, TransitionPreset::ToastEnter)
        }
    }
}

/// Docked edge for [`DrawerContainer`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DrawerDock {
    #[default]
    Left,
    Right,
}

impl DrawerDock {
    /// Computes `(visible_width_px, inner_prepaint_offset_x_px)` for a docked drawer of
    /// `full_width_px` at reveal `progress` (`0.0..=1.0`).
    ///
    /// - [`Self::Left`]: outer container grows rightward from `0..=visible_w`; inner fixed-width
    ///   content shifts left by `-(full_w - visible_w)` so its right edge stays flush with the
    ///   outer sliding edge while its left excess clips cleanly off-screen.
    /// - [`Self::Right`]: outer container is right-aligned at `(viewport_w - visible_w)..viewport_w`
    ///   so its child already lays out starting at the sliding left edge (`offset_x == 0.0`),
    ///   while the trailing right excess clips cleanly past the viewport edge.
    #[inline]
    #[must_use]
    pub fn slide_geometry(self, full_width_px: f32, progress: f32) -> (f32, f32) {
        let full_w = full_width_px.max(0.0);
        let p = progress.clamp(0.0, 1.0);
        let visible_w = full_w * p;
        let offset_x = match self {
            Self::Left => -(full_w - visible_w),
            Self::Right => 0.0,
        };
        (visible_w, offset_x)
    }
}

/// Docked slide-over drawer container that smoothly reveals width (`0..=width_px`) while
/// translating its fixed-width inner subtree via [`PrepaintMotionElement`] so inner controls
/// and labels **never reflow or re-wrap** mid-animation.
#[derive(IntoElement)]
pub struct DrawerContainer {
    dock: DrawerDock,
    width_px: f32,
    progress: f32,
    bordered: bool,
    shadowed: bool,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    children: Vec<AnyElement>,
}

impl DrawerContainer {
    pub fn new(dock: DrawerDock, width_px: f32, progress: f32, theme: &ComponentTheme) -> Self {
        Self {
            dock,
            width_px,
            progress,
            bordered: true,
            shadowed: false,
            theme: *theme,
            motion: None,
            children: Vec::new(),
        }
    }

    pub fn bordered(mut self, bordered: bool) -> Self {
        self.bordered = bordered;
        self
    }

    pub fn shadowed(mut self, shadowed: bool) -> Self {
        self.shadowed = shadowed;
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }
}

impl ParentElement for DrawerContainer {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for DrawerContainer {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = self.progress.clamp(0.0, 1.0);
        if p <= 0.001 {
            return div().w(ui_rem(0.0)).h_full().into_any_element();
        }
        let policy = resolve_motion(self.motion, cx);
        let metrics = ViewportScaleMetrics::from_window(window);
        let full_w = metrics
            .clamp_drawer_width_rems(self.width_px, 0.55, 120.0)
            .0
            * BASE_UI_REM_PX;
        let (visible_w, offset_x) = self.dock.slide_geometry(full_w, p);

        let inner = div()
            .relative()
            .w(ui_rem(full_w))
            .h_full()
            .flex_shrink_0()
            .bg(self.theme.surface)
            .opacity((0.25 + 0.75 * p).clamp(0.0, 1.0))
            .flex()
            .flex_col()
            .when(self.bordered && self.dock == DrawerDock::Left, |d| {
                d.border_r_1().border_color(self.theme.border_divider)
            })
            .when(self.bordered && self.dock == DrawerDock::Right, |d| {
                d.border_l_1().border_color(self.theme.border_divider)
            })
            .child(
                AcrylicBackdrop::new(
                    AcrylicSurfaceKind::DockedPanel,
                    self.theme.surface,
                    &self.theme,
                )
                .quality_tier(BackdropQualityTier::from_policy(
                    &policy,
                    self.theme.high_contrast,
                )),
            )
            .children(self.children);

        let clipped =
            PrepaintMotionElement::new(inner, point(metrics.scale.to_px(offset_x), px(0.0)), true);

        div()
            .w(ui_rem(visible_w))
            .h_full()
            .flex_shrink_0()
            .overflow_hidden()
            .when(self.shadowed, |d| {
                d.shadow(self.theme.popover_shadow(&policy))
            })
            .child(clipped)
            .into_any_element()
    }
}

/// Expandable disclosure section with smooth GPU-rotated chevron (`0° ↔ 90°`) and body fade reveal.
#[derive(IntoElement)]
pub struct CollapsibleSection {
    id: ElementId,
    title: SharedString,
    trailing: Option<SharedString>,
    open: bool,
    chevron_icon: IconSource,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_toggle: Option<ClickHandler>,
    children: Vec<AnyElement>,
}

impl CollapsibleSection {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        open: bool,
        chevron_icon: impl Into<IconSource>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            trailing: None,
            open,
            chevron_icon: chevron_icon.into(),
            theme: *theme,
            motion: None,
            on_toggle: None,
            children: Vec::new(),
        }
    }

    pub fn trailing(mut self, trailing: impl Into<SharedString>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    pub fn motion(mut self, policy: MotionPolicy) -> Self {
        self.motion = Some(policy);
        self
    }

    pub fn on_toggle(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }
}

impl ParentElement for CollapsibleSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for CollapsibleSection {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        crate::kit_theme::ensure_kit_theme_initialized(cx);
        let policy = resolve_motion(self.motion, cx);
        crate::kit_theme::sync_kit_motion(policy, cx);
        let hover_bg = self.theme.control_hover;
        let chevron_ic = self.chevron_icon;
        let chevron_fg = self.theme.text_muted;
        let rot_target = if self.open { 90.0 } else { 0.0 };

        let radius_sm = self.theme.radius_sm;
        let text_color = self.theme.text;
        let text_muted = self.theme.text_muted;
        let title = self.title;
        let trailing = self.trailing;
        let on_toggle = self.on_toggle;

        let header = with_hover_motion("collapsible-header-hover", true, &policy, move |hover_t| {
            let bg = lerp_hsla(transparent_black(), hover_bg, hover_t);
            div()
                .id("collapsible-header")
                .w_full()
                .px(ui_rem(6.0))
                .py(ui_rem(6.0))
                .rounded(ui_rem(radius_sm))
                .bg(bg)
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(6.0))
                .cursor_pointer()
                .when_some(on_toggle, |d, cb| {
                    d.on_click(move |_, window, cx| cb(window, cx))
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            with_motion_value(
                                "collapsible-chevron",
                                div().flex().items_center().justify_center(),
                                rot_target,
                                &policy,
                                SpringPreset::Snappy,
                                MotionTokens::DEFAULT.fast,
                                move |wrap, deg| {
                                    wrap.child(
                                        Icon::new(chevron_ic, 13.0, chevron_fg).rotate_deg(deg),
                                    )
                                },
                            )
                            .channel(MotionChannel::Control),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .whitespace_nowrap()
                                .text_size(ui_rem(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_color)
                                .truncate()
                                .child(title),
                        ),
                )
                .when_some(trailing, |d, right| {
                    d.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(ui_rem(11.0))
                            .text_color(text_muted)
                            .child(right),
                    )
                })
        });

        let collapsible_id = self.id.clone();
        let mut collapsible = gpui_kit::component::collapsible::Collapsible::new()
            .open(self.open)
            .content(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .pl(ui_rem(14.0))
                    .flex()
                    .flex_col()
                    .gap(ui_rem(6.0))
                    .children(self.children),
            );
        if policy.enabled && policy.control_transitions && policy.allows_springs() {
            collapsible = collapsible.motion_id(collapsible_id);
        }

        div()
            .id(self.id)
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(4.0))
            .child(header)
            .child(collapsible)
    }
}

/// Interactive list/menu row with leading icon or status dot, title/subtitle, trailing slot,
/// smooth active highlight, and tactile hover/press feedback.
#[derive(IntoElement)]
pub struct ListRow {
    id: ElementId,
    title: SharedString,
    subtitle: Option<SharedString>,
    icon: Option<IconSource>,
    status_color: Option<Hsla>,
    trailing: Option<AnyElement>,
    selected: bool,
    disabled: bool,
    compact: bool,
    theme: ComponentTheme,
    motion: Option<MotionPolicy>,
    on_click: Option<ClickHandler>,
    a11y: A11yProps,
    focus_handle: Option<FocusHandle>,
    on_roving_key: Option<RovingKeyHandler>,
}

impl ListRow {
    pub fn new(
        id: impl Into<ElementId>,
        title: impl Into<SharedString>,
        theme: &ComponentTheme,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            subtitle: None,
            icon: None,
            status_color: None,
            trailing: None,
            selected: false,
            disabled: false,
            compact: false,
            theme: *theme,
            motion: None,
            on_click: None,
            a11y: A11yProps::new().role(ComponentA11yRole::ListItem),
            focus_handle: None,
            on_roving_key: None,
        }
    }

    pub fn subtitle(mut self, subtitle: impl Into<SharedString>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn status_color(mut self, color: Hsla) -> Self {
        self.status_color = Some(color);
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_any_element());
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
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

impl FocusableControl for ListRow {
    fn a11y_props(&self) -> A11yProps {
        let mut props = self.a11y.clone();
        if props.label.is_none() {
            props.label = Some(self.title.clone());
        }
        if props.description.is_none() {
            props.description.clone_from(&self.subtitle);
        }
        if props.role.is_none() {
            props.role = Some(ComponentA11yRole::ListItem);
        }
        if props.selected.is_none() {
            props.selected = Some(self.selected);
        }
        props.disabled = self.disabled;
        props
    }
}

impl RenderOnce for ListRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let policy = resolve_motion(self.motion, cx);
        let theme = self.theme;
        let selected = self.selected;
        let disabled = self.disabled;
        let row_metrics = if self.compact {
            DensityMetrics::COMPACT
        } else {
            theme.metrics
        };
        let title = self.title;
        let subtitle = self.subtitle;
        let icon = self.icon;
        let status_color = self.status_color;
        let trailing = self.trailing;
        let on_click = self.on_click;
        let focus_handle = self.focus_handle;
        let on_roving_key = self.on_roving_key;
        let show_focus_ring = !disabled
            && (self.a11y.focus_ring
                || focus_handle
                    .as_ref()
                    .is_some_and(|fh| fh.is_focused(window)));
        let allow_detent = !disabled && !policy.effective_reduced_motion();
        let target = if selected && !disabled { 1.0 } else { 0.0 };

        with_motion_value(
            self.id,
            div(),
            target,
            &policy,
            SpringPreset::Snappy,
            MotionTokens::DEFAULT.micro,
            move |root, t| {
                let clamped = t.clamp(0.0, 1.0);
                let base_bg = lerp_hsla(transparent_black(), theme.accent_subtle, clamped);
                let title_fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(theme.text, theme.accent, clamped * 0.35)
                };
                let base_icon_fg = if disabled {
                    theme.disabled_text()
                } else {
                    lerp_hsla(
                        theme.text_muted.alpha(row_metrics.list_row_icon_alpha),
                        theme.accent,
                        clamped,
                    )
                };
                let hover_bg_target =
                    lerp_hsla(theme.control_hover, theme.accent_subtle_hover(), clamped);
                let hover_icon_target = lerp_hsla(theme.text, theme.accent, clamped);
                let active_bg = if selected {
                    theme.accent_subtle_pressed()
                } else {
                    theme.control_active
                };

                let row = with_hover_motion("list-row-hover", !disabled, &policy, move |hover_t| {
                    let bg = lerp_hsla(base_bg, hover_bg_target, hover_t);
                    let icon_fg = if disabled {
                        base_icon_fg
                    } else {
                        lerp_hsla(base_icon_fg, hover_icon_target, hover_t)
                    };

                    let mut text_col = div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(row_metrics.list_row_text_gap));
                    text_col = text_col.child(
                        div()
                            .text_size(ui_rem(row_metrics.list_row_title_font))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(title_fg)
                            .whitespace_nowrap()
                            .truncate()
                            .child(title),
                    );
                    if let Some(sub) = subtitle {
                        text_col = text_col.child(
                            div()
                                .text_size(ui_rem(10.5))
                                .text_color(if disabled {
                                    theme.disabled_text()
                                } else {
                                    theme.text_muted.alpha(row_metrics.list_row_sub_alpha)
                                })
                                .whitespace_nowrap()
                                .truncate()
                                .child(sub),
                        );
                    }

                    let mut row = root
                        .id("list-row-body")
                        .relative()
                        .w_full()
                        .min_w(ui_rem(0.0))
                        .px(ui_rem(row_metrics.list_row_px))
                        .py(ui_rem(row_metrics.list_row_py))
                        .rounded(ui_rem(theme.radius_sm))
                        .bg(bg)
                        .when(theme.high_contrast, |d| {
                            d.border_1().border_color(if selected {
                                theme.accent
                            } else {
                                transparent_black()
                            })
                        })
                        .flex()
                        .items_center()
                        .gap(ui_rem(8.0))
                        .when(show_focus_ring, |d| {
                            apply_inset_focus_ring(d, true, theme.radius_sm, &theme, theme.surface)
                        })
                        .when_some(status_color, |d, color| {
                            d.child(
                                div()
                                    .w(ui_rem(6.0))
                                    .h(ui_rem(6.0))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(if disabled { color.alpha(0.45) } else { color }),
                            )
                        })
                        .when_some(icon, |d, ic| {
                            d.child(render_svg_icon(ic, row_metrics.list_row_icon, icon_fg))
                        })
                        .child(text_col)
                        .when_some(trailing, |d, extra| {
                            d.child(div().flex_shrink_0().child(extra))
                        });

                    if !disabled {
                        let key_click = on_click.clone();
                        let key_roving = on_roving_key;
                        row = row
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
                                let styled = s.bg(active_bg);
                                if allow_detent {
                                    styled.relative().top(ui_rem(0.5))
                                } else {
                                    styled
                                }
                            })
                            .when_some(on_click, |d, handler| {
                                d.on_click(move |_, window, cx| handler(window, cx))
                            });
                    }
                    row
                });

                div().w_full().min_w(ui_rem(0.0)).child(row)
            },
        )
        .channel(MotionChannel::Control)
    }
}
