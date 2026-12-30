//! Keyword-detect temporary highlight border & top-right alert pill badge overlay
//! for `pawsh.triggers` (`TriggerAction::HighlightBadge`).
//!
//! Layout guarantees:
//! - The 4-sided rounded highlight frame is inset cleanly to the terminal viewport area
//!   clear of any active minimap/custom scrollbar rail (`ctx.scrollbar_inset_px`), so the
//!   right border, top-right/bottom-right rounded corners, and badge are **never** covered,
//!   dimmed, or clipped by the minimap in either `reserve_space` or translucent overlay mode.
//! - The border frame itself is strictly non-interactive (zero `.occlude()` / mouse listeners)
//!   so terminal text selection, hyperlinks, and minimap scrubbing remain 100% click-through.
//! - Only the compact top-right alert pill accepts pointer input for its one-click dismiss
//!   button (`TriggersMessage::DismissBadge`).
//! - Respects dark, light, and all High-Contrast themes (WCAG AA `>= 4.5:1` standard,
//!   WCAG AAA `>= 7.0:1` and zero text-occluding glow in High-Contrast) as well as
//!   `MotionPolicy` and `UiScale`.

use crate::ACTIONS;
use crate::state::{ActiveSessionBadge, TriggersMessage};
use gpui_kit::{
    AnyElement, BoxShadow, FontWeight, Hsla, InteractiveElement, IntoElement, MouseButton,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, div, point, px,
};
use pawsh_core::{CoreKey, RgbColor, contrast_ratio};
use pawsh_ui::components::{StatusDot, TooltipView};
use pawsh_ui::motion::{MotionExt, TransitionPreset};
use pawsh_ui::{
    HostActionSink, IconName, PaneOverlayContext, ResolvedTheme, UiScale, WorkspaceRenderView,
    contrast_fg_for, render_icon, rgb_to_hsla, ui_rem,
};
use std::rc::Rc;

/// Minimum WCAG AA text contrast ratio (`4.5:1`) enforced for standard-theme alert badges.
const WCAG_AA_CONTRAST: f32 = 4.5;
/// Minimum WCAG AAA text contrast ratio (`7.0:1`) enforced for High-Contrast alert badges.
const WCAG_AAA_CONTRAST: f32 = 7.0;
/// Minimum retained highlight frame width (in logical px) on ultra-narrow split panes.
const MIN_FRAME_WIDTH_PX: f32 = 24.0;

/// Resolved pixel geometry for the keyword-detect highlight border, its nested alert badge,
/// and the optional RunScript confirmation banner that may coexist in the top-right corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightFrameGeometry {
    /// Uniform outer breathing margin (logical px) separating the highlight frame from the
    /// pane's top, bottom, and left edges, and from the minimap's left hairline divider.
    pub frame_margin: f32,
    /// Right-edge inset (logical px) of the highlight frame relative to the pane's right edge.
    /// Always `>= frame_margin` and clears the full visual width of any active minimap rail.
    pub frame_right_inset: f32,
    /// Rounded corner radius (logical px) of the highlight frame.
    pub frame_radius: f32,
    /// Top inset (logical px) of the alert pill badge inside the highlight frame.
    pub badge_top: f32,
    /// Right inset (logical px) of the alert pill badge inside the highlight frame.
    pub badge_right: f32,
    /// Clamped maximum width (logical px) for the alert pill badge.
    pub badge_max_width: f32,
    /// Top offset (logical px) for the RunScript confirmation banner so it stacks cleanly below
    /// an active alert badge instead of overlapping it.
    pub script_banner_top: f32,
}

/// Computes deterministic, responsive geometry for the keyword-detect highlight border and badge.
///
/// Works identically across:
/// - Standard scrollbar mode (`scrollbar_inset_px == 0.0`)
/// - Minimap reserve-space mode (`scrollbar_inset_px == minimap.width_px`)
/// - Minimap translucent overlay mode (`scrollbar_inset_px == minimap.width_px`)
/// - Arbitrary minimap widths (`48..=112 px`), UI scales (`0.75x..=2.0x`), and narrow split panes.
#[must_use]
pub fn compute_highlight_frame_geometry(
    pane_width_px: f32,
    scrollbar_inset_px: f32,
    scale: UiScale,
    has_active_badge: bool,
) -> HighlightFrameGeometry {
    let frame_margin_px = scale.to_px_f32(2.0).clamp(1.5, 3.0);
    let raw_minimap = if scrollbar_inset_px.is_finite() {
        scrollbar_inset_px.max(0.0)
    } else {
        0.0
    };
    let has_minimap = raw_minimap > 0.5;
    let valid_pane_w = pane_width_px.is_finite() && pane_width_px > 0.0;

    let clamped_minimap = if valid_pane_w {
        let max_minimap = (pane_width_px - frame_margin_px * 2.0 - MIN_FRAME_WIDTH_PX).max(0.0);
        raw_minimap.min(max_minimap)
    } else {
        raw_minimap
    };

    let frame_right_inset_px = clamped_minimap + frame_margin_px;
    let frame_radius_px = scale.to_px_f32(6.0).clamp(4.0, 10.0);
    let badge_top_px = scale.to_px_f32(8.0);
    // When the minimap is active, the frame itself already clears the minimap rail, so an equal
    // 8px top/right inset tucks the alert pill symmetrically into the frame's top-right corner.
    // When using the standard overlay scrollbar (4–7px wide on the pane's right edge), give
    // slightly extra right clearance so the pill never touches the scrollbar thumb.
    let badge_right_px = if has_minimap {
        scale.to_px_f32(8.0)
    } else {
        scale.to_px_f32(12.0)
    };

    let desired_badge_max_w = scale.to_px_f32(184.0);
    let badge_max_width_px = if valid_pane_w && pane_width_px > 40.0 {
        // Subtract outer margins, both 2px border strokes (4px), badge right inset, and left margin.
        let frame_inner_w = (pane_width_px - frame_right_inset_px - frame_margin_px - 4.0).max(0.0);
        let available = (frame_inner_w - badge_right_px - scale.to_px_f32(8.0)).max(0.0);
        let floor_w = scale.to_px_f32(48.0).min(available);
        desired_badge_max_w.min(available.max(floor_w))
    } else {
        desired_badge_max_w
    };

    let script_banner_top_px = if has_active_badge {
        scale.to_px_f32(44.0)
    } else {
        scale.to_px_f32(10.0)
    };

    HighlightFrameGeometry {
        frame_margin: frame_margin_px,
        frame_right_inset: frame_right_inset_px,
        frame_radius: frame_radius_px,
        badge_top: badge_top_px,
        badge_right: badge_right_px,
        badge_max_width: badge_max_width_px,
        script_banner_top: script_banner_top_px,
    }
}

/// Resolved theme-, High-Contrast-, and WCAG-contrast-verified colors for the highlight frame
/// and nested alert pill badge.
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightVisualPalette {
    pub high_contrast: bool,
    pub border_rgb: RgbColor,
    pub border_color: Hsla,
    pub frame_shadows: Vec<BoxShadow>,
    pub badge_bg_rgb: RgbColor,
    pub badge_bg: Hsla,
    pub badge_border: Hsla,
    pub badge_dot: Hsla,
    pub badge_fg_rgb: RgbColor,
    pub badge_fg: Hsla,
    pub badge_dismiss_fg: Hsla,
    pub badge_dismiss_hover_bg: Hsla,
    pub badge_shadows: Vec<BoxShadow>,
}

fn pick_highest_contrast_rgb(candidates: &[RgbColor], background: RgbColor) -> RgbColor {
    let mut best = candidates
        .first()
        .copied()
        .unwrap_or(RgbColor::new(255, 255, 255));
    let mut best_ratio = contrast_ratio(best, background);
    for &candidate in candidates.iter().skip(1) {
        let ratio = contrast_ratio(candidate, background);
        if ratio > best_ratio {
            best = candidate;
            best_ratio = ratio;
        }
    }
    best
}

fn resolve_contrasting_text_rgb(
    preferred: RgbColor,
    background: RgbColor,
    min_ratio: f32,
) -> RgbColor {
    if contrast_ratio(preferred, background) >= min_ratio {
        return preferred;
    }
    let white = RgbColor::new(255, 255, 255);
    let near_black = RgbColor::new(11, 14, 20);
    if contrast_ratio(white, background) >= contrast_ratio(near_black, background) {
        white
    } else {
        near_black
    }
}

/// Resolves theme-calibrated border, inner glow, and alert badge colors from `accent_rgb`.
#[must_use]
pub fn resolve_highlight_visual_palette(
    accent_rgb: RgbColor,
    theme: &ResolvedTheme,
) -> HighlightVisualPalette {
    let c = &theme.palette.colors;
    let is_light = theme.palette.is_light;

    if theme.palette.high_contrast {
        // High-Contrast themes keep terminal text cells 100% free of translucent inner washes/glows
        // while enforcing crisp solid borders and WCAG AAA (`>= 7.0:1`) badge text contrast.
        let border_rgb = if contrast_ratio(accent_rgb, c.term_bg) >= WCAG_AA_CONTRAST {
            accent_rgb
        } else {
            pick_highest_contrast_rgb(&[accent_rgb, c.danger, c.accent, c.term_fg], c.term_bg)
        };
        let badge_bg_rgb = c.elevated;
        let preferred_fg = if contrast_ratio(border_rgb, badge_bg_rgb) >= WCAG_AAA_CONTRAST {
            border_rgb
        } else {
            c.text
        };
        let badge_fg_rgb =
            resolve_contrasting_text_rgb(preferred_fg, badge_bg_rgb, WCAG_AAA_CONTRAST);
        let badge_fg = rgb_to_hsla(badge_fg_rgb, 1.0);
        let border_color = rgb_to_hsla(border_rgb, 1.0);

        return HighlightVisualPalette {
            high_contrast: true,
            border_rgb,
            border_color,
            frame_shadows: Vec::new(),
            badge_bg_rgb,
            badge_bg: rgb_to_hsla(badge_bg_rgb, 1.0),
            badge_border: border_color,
            badge_dot: border_color,
            badge_fg_rgb,
            badge_fg,
            badge_dismiss_fg: badge_fg,
            badge_dismiss_hover_bg: rgb_to_hsla(border_rgb, 0.22),
            badge_shadows: Vec::new(),
        };
    }

    let border_color = rgb_to_hsla(accent_rgb, if is_light { 0.88 } else { 0.86 });
    let frame_shadows = vec![
        // Tight 1px inner sheen directly hugging the rounded stroke.
        BoxShadow {
            color: rgb_to_hsla(accent_rgb, if is_light { 0.12 } else { 0.18 }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(0.0),
            spread_radius: px(1.0),
            inset: true,
        },
        // Soft atmospheric perimeter glow framing the terminal viewport without obscuring content.
        BoxShadow {
            color: rgb_to_hsla(accent_rgb, if is_light { 0.13 } else { 0.22 }),
            offset: point(px(0.0), px(0.0)),
            blur_radius: px(14.0),
            spread_radius: px(0.0),
            inset: true,
        },
    ];

    let badge_bg_rgb = if is_light {
        c.elevated.lerp(accent_rgb, 0.15)
    } else {
        c.elevated.lerp(accent_rgb, 0.26)
    };
    let badge_bg_alpha = if is_light { 0.96 } else { 0.95 };
    let badge_bg = rgb_to_hsla(badge_bg_rgb, badge_bg_alpha);
    let badge_border = rgb_to_hsla(accent_rgb, if is_light { 0.78 } else { 0.84 });

    let preferred_fg = if is_light {
        accent_rgb.lerp(RgbColor::new(15, 20, 30), 0.56)
    } else {
        accent_rgb.lerp(RgbColor::new(255, 255, 255), 0.82)
    };
    let badge_fg_rgb = resolve_contrasting_text_rgb(preferred_fg, badge_bg_rgb, WCAG_AA_CONTRAST);
    let badge_fg = rgb_to_hsla(badge_fg_rgb, 1.0);
    // Guarantee legibility even if an extreme theme uses a very dark accent against a dark elevated bg.
    let badge_dot = if contrast_ratio(accent_rgb, badge_bg_rgb) >= 2.2 {
        rgb_to_hsla(accent_rgb, 1.0)
    } else {
        contrast_fg_for(badge_bg)
    };

    let mut badge_shadows = theme.components.control_shadow();
    badge_shadows.push(BoxShadow {
        color: rgb_to_hsla(accent_rgb, if is_light { 0.16 } else { 0.26 }),
        offset: point(px(0.0), px(2.0)),
        blur_radius: px(8.0),
        spread_radius: px(0.0),
        inset: false,
    });

    HighlightVisualPalette {
        high_contrast: false,
        border_rgb: accent_rgb,
        border_color,
        frame_shadows,
        badge_bg_rgb,
        badge_bg,
        badge_border,
        badge_dot,
        badge_fg_rgb,
        badge_fg,
        badge_dismiss_fg: badge_fg.alpha(0.76),
        badge_dismiss_hover_bg: badge_fg.alpha(0.14),
        badge_shadows,
    }
}

/// Renders the keyword-detect highlight border frame and nested top-right alert pill badge.
pub fn render_highlight_overlay(
    ctx: &PaneOverlayContext<'_>,
    badge: &ActiveSessionBadge,
    geo: HighlightFrameGeometry,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let palette = resolve_highlight_visual_palette(badge.color, theme);

    let session_id = ctx.session_id;
    let dismiss_sink = Rc::clone(sink);
    let close_tip = view.msg(CoreKey::CommonClose);
    let hover_bg = palette.badge_dismiss_hover_bg;

    let dismiss_btn = div()
        .id(("trig-highlight-badge-dismiss", session_id.as_u64()))
        .w(ui_rem(15.0))
        .h(ui_rem(15.0))
        .flex_shrink_0()
        .rounded(ui_rem(3.5))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .tooltip(TooltipView::for_text(close_tip, ct, motion))
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            dismiss_sink(
                ACTIONS.message(TriggersMessage::DismissBadge(session_id)),
                window,
                cx,
            );
        })
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .child(render_icon(IconName::Close, 9.5, palette.badge_dismiss_fg));

    let dot = StatusDot::new(palette.badge_dot)
        .size(6.0)
        .pulsing(("trig-highlight-dot", session_id.as_u64()), true)
        .motion(motion);

    let mut pill = div()
        .id(("trig-highlight-badge-pill", session_id.as_u64()))
        .max_w(px(geo.badge_max_width))
        .pl(ui_rem(7.0))
        .pr(ui_rem(4.0))
        .py(ui_rem(2.5))
        .rounded(ui_rem(6.0))
        .overflow_hidden()
        .bg(palette.badge_bg)
        .border_1()
        .border_color(palette.badge_border)
        .occlude()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(5.0))
        .child(dot)
        .child(
            div()
                .min_w(ui_rem(0.0))
                .whitespace_nowrap()
                .truncate()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(palette.badge_fg)
                .child(badge.label.clone()),
        )
        .child(dismiss_btn);

    if !palette.badge_shadows.is_empty() {
        pill = pill.shadow(palette.badge_shadows);
    }

    let pill_enter_id = SharedString::from(format!(
        "trig-highlight-badge-enter-{}-{}",
        ctx.pane_id.as_u64(),
        badge.created_at_ms
    ));
    let badge_anchor = div()
        .absolute()
        .top(px(geo.badge_top))
        .right(px(geo.badge_right))
        .child(pill.motion_enter(pill_enter_id, &motion, TransitionPreset::Fade));

    // Outer highlight frame: strictly non-interactive (zero `.id()` / `.occlude()` / mouse
    // listeners) so terminal text selection, links, and minimap scrubbing remain 100% pass-through.
    let mut frame = div()
        .absolute()
        .top(px(geo.frame_margin))
        .bottom(px(geo.frame_margin))
        .left(px(geo.frame_margin))
        .right(px(geo.frame_right_inset))
        .border_2()
        .border_color(palette.border_color)
        .rounded(px(geo.frame_radius))
        .child(badge_anchor);

    if !palette.frame_shadows.is_empty() {
        frame = frame.shadow(palette.frame_shadows);
    }

    frame.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pawsh_core::{SurfaceStyle, ThemePalette};

    #[test]
    fn frame_geometry_clears_minimap_at_all_widths_and_handles_standard_mode() {
        let scale = UiScale::new(1.0);

        // Standard scrollbar mode (minimap disabled -> scrollbar_inset_px == 0.0).
        let std_geo = compute_highlight_frame_geometry(900.0, 0.0, scale, true);
        assert!((std_geo.frame_margin - 2.0).abs() < 0.01);
        assert!((std_geo.frame_right_inset - 2.0).abs() < 0.01);
        assert!(
            std_geo.badge_right >= 12.0,
            "standard scrollbar mode should leave extra clearance for the overlay scrollbar"
        );
        assert!(std_geo.script_banner_top > 40.0);

        // Minimap enabled across min (48), default (72), and max (112) widths.
        for minimap_w in [48.0_f32, 72.0, 112.0] {
            let pane_w = 900.0_f32;
            let geo = compute_highlight_frame_geometry(pane_w, minimap_w, scale, true);
            let frame_right_x = pane_w - geo.frame_right_inset;
            let minimap_left_x = pane_w - minimap_w;
            assert!(
                frame_right_x < minimap_left_x,
                "highlight frame right edge ({frame_right_x}) must sit strictly left of minimap ({minimap_left_x}) for width={minimap_w}"
            );
            assert!(
                ((minimap_left_x - frame_right_x) - geo.frame_margin).abs() < 0.01,
                "breathing gap between frame right border and minimap should match frame_margin"
            );
            // Badge sits symmetrically inside the frame's top-right corner.
            assert!((geo.badge_top - geo.badge_right).abs() < 0.01);
        }

        // Without active badge, RunScript banner returns to its compact top offset.
        let no_badge_geo = compute_highlight_frame_geometry(900.0, 72.0, scale, false);
        assert!((no_badge_geo.script_banner_top - 10.0).abs() < 0.01);
    }

    #[test]
    fn frame_geometry_clamps_gracefully_on_narrow_panes_and_non_finite_inputs() {
        let scale = UiScale::new(1.0);

        // Very narrow split pane where minimap width approaches pane width.
        let narrow = compute_highlight_frame_geometry(120.0, 112.0, scale, true);
        let retained_w = 120.0 - narrow.frame_margin - narrow.frame_right_inset;
        assert!(
            retained_w >= MIN_FRAME_WIDTH_PX - 0.01,
            "highlight frame must retain >= {MIN_FRAME_WIDTH_PX}px width on ultra-narrow panes, got {retained_w}"
        );
        assert!(narrow.badge_max_width <= retained_w);

        // Zero / unknown pane width (initial layout pass before bounds capture) still clears minimap.
        let initial = compute_highlight_frame_geometry(0.0, 72.0, scale, true);
        assert!((initial.frame_right_inset - 74.0).abs() < 0.01);

        // NaN / negative inputs sanitize cleanly without panicking.
        let sanitized = compute_highlight_frame_geometry(f32::NAN, -24.0, scale, true);
        assert!(sanitized.frame_right_inset.is_finite());
        assert!((sanitized.frame_right_inset - sanitized.frame_margin).abs() < 0.01);
        assert!(sanitized.badge_max_width > 0.0);
    }

    #[test]
    fn frame_geometry_scales_cleanly_across_ui_scales() {
        for factor in [0.75_f32, 1.0, 1.25, 1.5, 2.0] {
            let scale = UiScale::new(factor);
            let geo = compute_highlight_frame_geometry(1000.0, 72.0, scale, true);
            assert!(geo.frame_margin >= 1.5 && geo.frame_margin <= 3.0);
            assert!(geo.frame_right_inset > 72.0);
            assert!(geo.frame_radius >= 4.0 && geo.frame_radius <= 10.0);
            assert!(geo.badge_max_width > 0.0);
        }
    }

    #[test]
    fn visual_palette_enforces_wcag_contrast_across_themes_and_colors() {
        let dark = ResolvedTheme::resolve(
            &ThemePalette::core_default(),
            &SurfaceStyle::acrylic_default(),
        );
        let light = ResolvedTheme::resolve(
            &ThemePalette::core_light_default(),
            &SurfaceStyle::acrylic_default(),
        );
        let hc_dark = ResolvedTheme::resolve(
            &ThemePalette::core_high_contrast_dark(),
            &SurfaceStyle::core_opaque(),
        );
        let hc_light = ResolvedTheme::resolve(
            &ThemePalette::core_high_contrast_light(),
            &SurfaceStyle::core_opaque(),
        );

        let colors = [
            RgbColor::from_u32(0xEF4444), // FATAL red
            RgbColor::from_u32(0xF59E0B), // WARN amber
            RgbColor::from_u32(0x10B981), // OK emerald
            RgbColor::from_u32(0x38BDF8), // INFO sky
            RgbColor::from_u32(0xFFFFFF), // Pure white edge case
            RgbColor::from_u32(0x000000), // Pure black edge case
        ];

        for &rgb in &colors {
            for (name, theme) in [("dark", &dark), ("light", &light)] {
                let pal = resolve_highlight_visual_palette(rgb, theme);
                assert!(!pal.high_contrast);
                assert_ne!(pal.frame_shadows.len(), 0);
                let ratio = contrast_ratio(pal.badge_fg_rgb, pal.badge_bg_rgb);
                assert!(
                    ratio >= WCAG_AA_CONTRAST,
                    "{name} theme badge contrast {ratio:.2}:1 fell below WCAG AA for {rgb:?}"
                );
            }

            for (name, theme) in [("hc_dark", &hc_dark), ("hc_light", &hc_light)] {
                let pal = resolve_highlight_visual_palette(rgb, theme);
                assert!(pal.high_contrast);
                assert_eq!(
                    pal.frame_shadows.len(),
                    0,
                    "{name} High-Contrast theme must not paint inner glow over WCAG AAA terminal text"
                );
                assert_eq!(pal.badge_shadows.len(), 0);
                let fg_ratio = contrast_ratio(pal.badge_fg_rgb, pal.badge_bg_rgb);
                assert!(
                    fg_ratio >= WCAG_AAA_CONTRAST,
                    "{name} HC badge contrast {fg_ratio:.2}:1 fell below WCAG AAA for {rgb:?}"
                );
                let border_ratio = contrast_ratio(pal.border_rgb, theme.palette.colors.term_bg);
                assert!(
                    border_ratio >= WCAG_AA_CONTRAST,
                    "{name} HC border contrast {border_ratio:.2}:1 fell below 4.5:1 for {rgb:?}"
                );
            }
        }
    }
}
