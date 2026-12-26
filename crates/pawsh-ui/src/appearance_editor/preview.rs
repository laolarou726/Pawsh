//! Live Preview mini terminal card and appearance preview resolver for [`super`].

use super::{AppearanceEditorLabels, AppearanceEditorProps, resolve_theme_palette_by_id};
use crate::icons::{IconName, render_icon};
use crate::theme_runtime::rgb_to_hsla;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    SharedString, Styled, StyledImage, div, img, px,
};
use pawsh_components::{Badge, ControlSize, Tone, ui_rem};
use pawsh_config::global_baseline_from_terminal;
use pawsh_core::{
    AppearanceOverrides, BackgroundImageFit, CursorShape, GlobalAppearanceBaseline,
    ResolvedAppearance, RgbColor, ThemePalette, f32_to_u8_clamped,
};

/// Computes the live [`ResolvedAppearance`] and effective preview [`ThemePalette`] from
/// [`AppearanceEditorProps`] so both tests and the preview card share identical math.
#[must_use]
pub fn resolve_preview_appearance(
    props: &AppearanceEditorProps<'_>,
) -> (GlobalAppearanceBaseline, ResolvedAppearance, ThemePalette) {
    let baseline = global_baseline_from_terminal(
        props.global_terminal,
        props.global_theme.palette.id.clone(),
        props.global_theme.eff_window_opacity,
        props.global_theme.palette.high_contrast,
        None,
        AppearanceOverrides::DEFAULT_BACKGROUND_IMAGE_OPACITY,
        BackgroundImageFit::Cover,
    );
    let overrides = props.draft.to_overrides().unwrap_or_default();
    let resolved = overrides.resolve_with_env(&baseline, props.env_style);
    let mut palette = if resolved.theme_overridden {
        resolve_theme_palette_by_id(props.services, &resolved.theme_id)
            .filter(|p| !props.global_theme.palette.high_contrast || p.high_contrast)
            .unwrap_or_else(|| props.global_theme.palette.clone())
    } else {
        props.global_theme.palette.clone()
    };
    if !palette.high_contrast
        && let Some(tint_rgb) = resolved.bg_tint
        && resolved.bg_tint_alpha > 0.001
    {
        palette.colors.term_bg = palette
            .colors
            .term_bg
            .lerp(tint_rgb, resolved.bg_tint_alpha);
    }
    (baseline, resolved, palette)
}

/// Renders the embedded Live Preview mini terminal card displaying the exact resolved theme
/// palette, background opacity, background image, font family/size/line-height, cursor shape,
/// and cursor blink state in real time.
pub fn render_appearance_preview_card(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
) -> AnyElement {
    let ui_theme = props.global_theme;
    let ct = &ui_theme.components;
    let (_baseline, resolved, palette) = resolve_preview_appearance(props);

    let eff_opacity = if palette.high_contrast {
        1.0
    } else {
        resolved.opacity.clamp(0.0, 1.0)
    };
    let opacity_pct = f32_to_u8_clamped((eff_opacity * 100.0).round()).min(100);
    let preview_font_px = resolved.font_size.clamp(9.0, 20.0);
    let preview_line_h = (preview_font_px * resolved.line_height).round().max(13.0);

    let header_bar = build_preview_header(props, labels, &resolved, &palette, opacity_pct);
    let viewport = build_preview_viewport(
        props,
        &resolved,
        &palette,
        eff_opacity,
        preview_font_px,
        preview_line_h,
    );

    div()
        .id(SharedString::from(format!(
            "{}-appearance-live-preview",
            props.id_prefix
        )))
        .w_full()
        .rounded(ui_rem(ct.radius_sm))
        .overflow_hidden()
        .border_1()
        .border_color(
            if let Some(env) = props.env_style
                && let Some(border_rgb) = env.border_color
            {
                rgb_to_hsla(border_rgb, 0.72)
            } else {
                ct.border_subtle
            },
        )
        .flex()
        .flex_col()
        .child(header_bar)
        .child(viewport)
        .into_any_element()
}

fn build_preview_header(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    resolved: &ResolvedAppearance,
    palette: &ThemePalette,
    opacity_pct: u8,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let c = &palette.colors;
    let muted = rgb_to_hsla(c.text_muted, 1.0);

    let cursor_shape_str = match resolved.cursor_shape {
        CursorShape::Block | CursorShape::HollowBlock => labels.cursor_block.as_ref(),
        CursorShape::Beam => labels.cursor_bar.as_ref(),
        CursorShape::Underline => labels.cursor_underline.as_ref(),
        CursorShape::Hidden => labels.blink_off.as_ref(),
    };
    let blink_str = if resolved.cursor_blink {
        labels.blink_on.as_ref()
    } else {
        labels.blink_off.as_ref()
    };
    let summary_text = format!(
        "{} · {} {:.1}pt × {:.2} · {} ({}) · {}%",
        palette.name,
        resolved.font_family,
        resolved.font_size,
        resolved.line_height,
        cursor_shape_str,
        blink_str,
        opacity_pct
    );

    let mut header_bar = div()
        .w_full()
        .px(ui_rem(9.0))
        .py(ui_rem(4.5))
        .bg(rgb_to_hsla(c.surface, 1.0))
        .border_b_1()
        .border_color(rgb_to_hsla(c.border, 0.55))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(5.0))
                .child(render_icon(
                    IconName::Terminal,
                    11.0,
                    rgb_to_hsla(c.accent, 1.0),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(ui_rem(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(summary_text),
                ),
        );

    if resolved.bg_tint.is_some() {
        header_bar = header_bar.child(
            Badge::new(labels.env_tint_preview_badge.clone(), ct)
                .tone(Tone::Warning)
                .size(ControlSize::Xs),
        );
    }

    header_bar.into_any_element()
}

fn build_preview_viewport(
    props: &AppearanceEditorProps<'_>,
    resolved: &ResolvedAppearance,
    palette: &ThemePalette,
    eff_opacity: f32,
    preview_font_px: f32,
    preview_line_h: f32,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let c = &palette.colors;
    let ansi = &palette.ansi;
    let term_bg = rgb_to_hsla(c.term_bg, eff_opacity);
    let term_fg = rgb_to_hsla(c.term_fg, 1.0);
    let cursor_color = rgb_to_hsla(c.cursor, 1.0);
    let cursor_text = rgb_to_hsla(c.cursor_text, 1.0);
    let green = rgb_to_hsla(ansi.green, 1.0);
    let cyan = rgb_to_hsla(ansi.cyan, 1.0);
    let yellow = rgb_to_hsla(ansi.yellow, 1.0);
    let blue = rgb_to_hsla(ansi.blue, 1.0);
    let red = rgb_to_hsla(ansi.red, 1.0);

    // Subtle checkerboard-style backdrop strip visible behind translucent terminal previews.
    let mut viewport = div()
        .id(SharedString::from(format!(
            "{}-appearance-preview-viewport",
            props.id_prefix
        )))
        .relative()
        .w_full()
        .overflow_hidden()
        .rounded_b(ui_rem(ct.radius_sm))
        .bg(if eff_opacity < 0.995 {
            rgb_to_hsla(
                if palette.is_light {
                    RgbColor::new(203, 213, 225)
                } else {
                    RgbColor::new(51, 65, 85)
                },
                0.55,
            )
        } else {
            term_bg
        });

    // Terminal base fill layer (exact opacity)
    viewport = viewport.child(div().absolute().inset_0().bg(term_bg));

    // Optional background image preview layer (non-blocking GPUI `img` with fallback;
    // suppressed under High Contrast themes to match runtime WCAG AAA protection)
    if !palette.high_contrast
        && let Some(ref bg_path) = resolved.background_image
        && resolved.background_image_opacity > 0.001
    {
        let fit = match resolved.background_image_fit {
            BackgroundImageFit::Cover | BackgroundImageFit::Tile => ObjectFit::Cover,
            BackgroundImageFit::Contain => ObjectFit::Contain,
            BackgroundImageFit::Fill => ObjectFit::Fill,
            BackgroundImageFit::Center => ObjectFit::None,
        };
        viewport = viewport.child(
            div().absolute().inset_0().overflow_hidden().child(
                img(bg_path.clone())
                    .size_full()
                    .object_fit(fit)
                    .opacity(resolved.background_image_opacity.clamp(0.0, 1.0))
                    .with_fallback(|| div().into_any_element()),
            ),
        );
    }

    let cursor_el = build_cursor_glyph(
        resolved.cursor_shape,
        preview_font_px,
        preview_line_h,
        cursor_color,
        cursor_text,
    );

    let sample_lines = div()
        .relative()
        .w_full()
        .px(ui_rem(10.0))
        .py(ui_rem(8.0))
        .font_family(SharedString::from(resolved.font_family.clone()))
        .text_size(px(preview_font_px))
        .line_height(px(preview_line_h))
        .text_color(term_fg)
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .text_color(green)
                        .child(props.sample_title.to_string()),
                )
                .child(div().text_color(cyan).child("~/workspace"))
                .child(div().text_color(yellow).child("(main)"))
                .child(div().text_color(term_fg).child("$ ls -la")),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(div().text_color(blue).child("src/"))
                .child(div().text_color(term_fg).child("Cargo.toml"))
                .child(div().text_color(green).child("pawsh"))
                .child(div().text_color(red).child("alert.log")),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(div().text_color(green).child("❯"))
                .child(div().text_color(term_fg).child("status --live"))
                .child(cursor_el),
        );

    viewport.child(sample_lines).into_any_element()
}

fn build_cursor_glyph(
    shape: CursorShape,
    preview_font_px: f32,
    preview_line_h: f32,
    cursor_color: gpui_kit::Hsla,
    cursor_text: gpui_kit::Hsla,
) -> AnyElement {
    match shape {
        CursorShape::Block => div()
            .px(px(2.0))
            .h(px(preview_line_h))
            .bg(cursor_color)
            .text_color(cursor_text)
            .flex()
            .items_center()
            .child(" ")
            .into_any_element(),
        CursorShape::HollowBlock => div()
            .w(px((preview_font_px * 0.62).max(6.0)))
            .h(px(preview_line_h))
            .border_1()
            .border_color(cursor_color)
            .into_any_element(),
        CursorShape::Beam => div()
            .w(px(2.0))
            .h(px(preview_line_h))
            .bg(cursor_color)
            .into_any_element(),
        CursorShape::Underline => div()
            .w(px((preview_font_px * 0.62).max(6.0)))
            .h(px(preview_line_h))
            .flex()
            .items_end()
            .child(div().w_full().h(px(2.0)).bg(cursor_color))
            .into_any_element(),
        CursorShape::Hidden => div().into_any_element(),
    }
}
