//! Subtle non-interactive per-pane environment border & corner badge overlay so split panes
//! connected to different environments (e.g. Prod next to Dev) are immediately distinguishable.

use crate::rules::EnvIsolationState;
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_ui::components::{Icon, StatusDot};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::ui_rem;
use pawsh_ui::{ICON_SM, IconName, PaneOverlayContext, WorkspaceRenderView, rgb_to_hsla};

/// Renders per-pane environment isolation borders and corner environment badge via
/// `UiPlugin::render_pane_overlay`.
///
/// Strictly non-interactive (zero click handlers) so terminal mouse selection & focus pass through.
pub fn render_env_pane_overlay(
    state: &EnvIsolationState,
    ctx: &PaneOverlayContext<'_>,
    view: &WorkspaceRenderView<'_>,
) -> Vec<AnyElement> {
    let config = &state.config;
    if !config.enabled {
        return Vec::new();
    }

    let style = match ctx.active_env_style {
        Some(s) => s.clone(),
        None => match state.resolve_session(ctx.session_id, ctx.target) {
            Some(s) => s,
            None => return Vec::new(),
        },
    };

    let theme = view.theme.as_ref();
    let motion = view.effective_motion();
    let mut elements = Vec::with_capacity(5);

    // 1. Highlighted per-pane perimeter border strips ONLY in multi-pane layouts
    // (single-pane and zoomed tabs already receive the window-level perimeter border from Core,
    // so skipping per-pane strips avoids a double border and keeps the scrollbar/gutter clear).
    let active_tab_pane_count = view
        .tabs
        .iter()
        .find(|t| t.id == view.active_tab)
        .map_or(1, |t| t.pane_count);
    let show_pane_border = active_tab_pane_count > 1 && view.zoomed_pane.is_none();

    if config.enable_border_highlight
        && show_pane_border
        && let Some(border_rgb) = style.border_color
        && style.border_width_px > 0.0
    {
        let width_px = style.border_width_px.clamp(1.0, 2.5);
        let alpha = if ctx.is_focused { 0.85 } else { 0.42 };
        let color = rgb_to_hsla(border_rgb, alpha);

        elements.push(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(width_px))
                .bg(color)
                .into_any_element(),
        );
        elements.push(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(width_px))
                .bg(color)
                .into_any_element(),
        );
        elements.push(
            div()
                .absolute()
                .top(px(width_px))
                .bottom(px(width_px))
                .left_0()
                .w(px(width_px))
                .bg(color)
                .into_any_element(),
        );
        elements.push(
            div()
                .absolute()
                .top(px(width_px))
                .bottom(px(width_px))
                .right_0()
                .w(px(width_px))
                .bg(color)
                .into_any_element(),
        );
    }

    // 2. Subtle non-interactive bottom-right corner environment badge pill
    // (inset right(18px) clear of the terminal scrollbar; SCP toasts sit above at bottom(36px)
    // and Core session notices sit at top(12px)).
    if config.enable_pane_badge && !style.label.trim().is_empty() {
        let accent_rgb = style
            .border_color
            .or(style.tab_accent)
            .or(style.titlebar_tint)
            .unwrap_or(theme.palette.colors.accent);
        let badge_fg = if theme.palette.is_light {
            rgb_to_hsla(accent_rgb.lerp(theme.palette.colors.text, 0.35), 1.0)
        } else {
            rgb_to_hsla(accent_rgb, 0.95)
        };
        let badge_bg = rgb_to_hsla(
            theme
                .palette
                .colors
                .elevated
                .lerp(accent_rgb, if theme.palette.is_light { 0.14 } else { 0.20 }),
            if theme.palette.is_light { 0.94 } else { 0.90 },
        );
        let badge_border = rgb_to_hsla(accent_rgb, if ctx.is_focused { 0.58 } else { 0.36 });

        let mut badge = div()
            .max_w(ui_rem(160.0))
            .px(ui_rem(7.0))
            .py(ui_rem(2.0))
            .rounded(ui_rem(theme.components.radius_xs + 1.0))
            .overflow_hidden()
            .whitespace_nowrap()
            .bg(badge_bg)
            .border_1()
            .border_color(badge_border)
            .shadow(theme.components.control_shadow())
            .flex()
            .flex_row()
            .items_center()
            .gap(ui_rem(4.0))
            .text_size(ui_rem(10.0))
            .font_weight(FontWeight::BOLD)
            .text_color(badge_fg);

        if style.require_broadcast_confirm {
            badge = badge.child(Icon::new(IconName::ShieldAlert, ICON_SM - 3.0, badge_fg));
        } else {
            badge = badge.child(StatusDot::new(badge_fg).size(5.0));
        }

        let enter_id = SharedString::from(format!(
            "env-pane-badge-{}-{}",
            ctx.pane_id.as_u64(),
            style.id
        ));
        let badge = badge.child(
            div()
                .min_w(ui_rem(0.0))
                .whitespace_nowrap()
                .truncate()
                .child(style.label),
        );

        elements.push(
            div()
                .absolute()
                .bottom(ui_rem(8.0))
                .right(px(ctx.scrollbar_inset_px + view.scale().to_px_f32(10.0)))
                .child(badge.motion_enter(enter_id, &motion, TransitionPreset::Fade))
                .into_any_element(),
        );
    }

    elements
}
