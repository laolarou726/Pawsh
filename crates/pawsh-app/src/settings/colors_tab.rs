//! `Colors` tab: Live ANSI preview strip, inline Hex / RGB / HSL / Swatch color editor,
//! 10 UI Chrome tokens, Terminal Core tokens, and full 16-color ANSI matrix.

use super::color_math::{
    HslColor, contrast_ratio, contrasting_label_rgb, curated_swatches, hsl_to_rgb, rgb_to_hsl,
    wcag_grade,
};
use super::state::{
    ColorSliderMode, ColorSlotId, SettingsAction, SettingsCallback, SettingsInputFocus,
    SettingsUiState,
};
use super::widgets::{
    accent_soft_bg, control_bg, hairline_border, preset_chip, section_header, step_button,
};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::RgbColor;

const SLIDER_STEPS: usize = 24;

/// Renders the `Colors` tab content inside the Settings slide-over panel.
pub fn render_colors_tab(
    ui: &SettingsUiState,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(render_live_ansi_preview(theme))
        .child(render_inline_color_editor(ui, theme, on_action))
        .child(render_token_grid(
            "UI CHROME COLORS (10)",
            &ColorSlotId::UI_CHROME,
            ui.selected_slot,
            theme,
            on_action,
        ))
        .child(render_token_grid(
            "TERMINAL CORE PALETTE",
            &ColorSlotId::TERMINAL_CORE,
            ui.selected_slot,
            theme,
            on_action,
        ))
        .child(render_ansi_matrix(ui.selected_slot, theme, on_action))
        .into_any_element()
}

/// Compact live preview banner displaying terminal bg/fg/cursor/selection and all 16 ANSI colors.
fn render_live_ansi_preview(theme: &ResolvedTheme) -> AnyElement {
    let t = &theme.theme;
    let c = &t.colors;

    let mut ansi_normal_row = div().flex().gap(px(3.0));
    for idx in 0..8u8 {
        let color = t.ansi.get(idx).unwrap_or(RgbColor::BLACK);
        ansi_normal_row = ansi_normal_row.child(
            div()
                .w(px(12.0))
                .h(px(10.0))
                .rounded(px(2.0))
                .bg(rgb_to_hsla(color, 1.0)),
        );
    }

    let mut ansi_bright_row = div().flex().gap(px(3.0));
    for idx in 8..16u8 {
        let color = t.ansi.get(idx).unwrap_or(RgbColor::BLACK);
        ansi_bright_row = ansi_bright_row.child(
            div()
                .w(px(12.0))
                .h(px(10.0))
                .rounded(px(2.0))
                .bg(rgb_to_hsla(color, 1.0)),
        );
    }

    div()
        .w_full()
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(8.0))
        .bg(rgb_to_hsla(c.term_bg, 0.96))
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(11.0))
                        .child(div().text_color(rgb_to_hsla(c.accent, 1.0)).child("pawsh"))
                        .child(div().text_color(rgb_to_hsla(t.ansi.green, 1.0)).child("main"))
                        .child(div().text_color(rgb_to_hsla(c.term_fg, 1.0)).child("$ ls -la"))
                        .child(
                            div()
                                .w(px(6.0))
                                .h(px(12.0))
                                .rounded(px(1.0))
                                .bg(rgb_to_hsla(c.cursor, 1.0)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(5.0))
                        .text_size(px(10.0))
                        .child(
                            div()
                                .px(px(4.0))
                                .py(px(1.0))
                                .rounded(px(3.0))
                                .bg(rgb_to_hsla(c.selection_bg, 0.95))
                                .text_color(rgb_to_hsla(c.selection_fg, 1.0))
                                .child("selected"),
                        )
                        .child(div().text_color(rgb_to_hsla(t.ansi.cyan, 1.0)).child("Cargo.toml"))
                        .child(div().text_color(rgb_to_hsla(t.ansi.yellow, 1.0)).child("docs/")),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(ansi_normal_row)
                .child(ansi_bright_row),
        )
        .into_any_element()
}

/// Interactive inline color editor with before/after swatch, WCAG contrast pill,
/// Hex input, RGB/HSL gradient sliders, and 16 curated harmony swatches.
fn render_inline_color_editor(
    ui: &SettingsUiState,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let slot = ui.selected_slot;
    let current = slot.read_from(&theme.theme);
    let original = ui.original_slot_color.unwrap_or(current);
    let changed = current != original;

    // Optional WCAG contrast badge for foreground/text tokens
    let contrast_badge = slot.contrast_background(&theme.theme).map(|bg_ref| {
        let ratio = contrast_ratio(current, bg_ref);
        let grade = wcag_grade(ratio);
        let badge_color = if ratio >= 4.5 {
            theme.success
        } else if ratio >= 3.0 {
            theme.warning
        } else {
            theme.danger
        };
        let badge_bg = if ratio >= 4.5 {
            rgb_to_hsla(theme.theme.colors.success, 0.14)
        } else if ratio >= 3.0 {
            rgb_to_hsla(theme.theme.colors.warning, 0.16)
        } else {
            rgb_to_hsla(theme.theme.colors.danger, 0.16)
        };
        div()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(badge_bg)
            .text_size(px(10.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(badge_color)
            .child(format!("{ratio:.1}:1 {grade}"))
    });

    // Header: Token name + Contrast badge + Before/After pill + Revert
    let mut header_right = div().flex().items_center().gap(px(6.0));
    if let Some(badge) = contrast_badge {
        header_right = header_right.child(badge);
    }

    // Live before/after split swatch comparison pill
    let before_after_pill = div()
        .h(px(20.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .child(
            div()
                .w(px(20.0))
                .h_full()
                .bg(rgb_to_hsla(original, 1.0)),
        )
        .child(
            div()
                .w(px(20.0))
                .h_full()
                .bg(rgb_to_hsla(current, 1.0)),
        );
    header_right = header_right.child(before_after_pill);

    if changed {
        let cb_revert = on_action.clone();
        header_right = header_right.child(
            div()
                .id("color-editor-revert")
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(rgb_to_hsla(theme.theme.colors.border, 0.45))
                .text_size(px(10.0))
                .text_color(theme.text)
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .on_click(move |_, window, cx| {
                    cb_revert(
                        SettingsAction::SetThemeColor {
                            slot,
                            color: original,
                        },
                        window,
                        cx,
                    );
                })
                .child("Revert"),
        );
    }

    // Hex input row + RGB / HSL mode switcher
    let hex_focused = ui.input_focus == SettingsInputFocus::HexColor;
    let hex_border = if ui.hex_invalid {
        theme.danger
    } else if hex_focused {
        theme.accent
    } else {
        hairline_border(theme)
    };
    let hex_display = if hex_focused {
        format!("{}|", ui.hex_input)
    } else if ui.hex_input.is_empty() {
        current.to_hex()
    } else {
        ui.hex_input.clone()
    };

    let cb_hex_focus = on_action.clone();
    let hex_field = div()
        .id("color-editor-hex-input")
        .flex_1()
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .bg(rgb_to_hsla(theme.theme.colors.surface, 0.9))
        .border_1()
        .border_color(hex_border)
        .flex()
        .items_center()
        .justify_between()
        .cursor_text()
        .on_click(move |_, window, cx| {
            let next_focus = if hex_focused {
                SettingsInputFocus::None
            } else {
                SettingsInputFocus::HexColor
            };
            cb_hex_focus(SettingsAction::SetInputFocus(next_focus), window, cx);
        })
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if ui.hex_invalid {
                    theme.danger
                } else {
                    theme.text
                })
                .child(hex_display),
        )
        .child(
            div()
                .text_size(px(10.0))
                .text_color(if hex_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(if hex_focused { "HEX ↵" } else { "HEX" }),
        );

    let mode_toggle = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .child(preset_chip(
            "color-mode-rgb",
            "RGB",
            ui.slider_mode == ColorSliderMode::Rgb,
            false,
            theme,
            SettingsAction::SetColorSliderMode(ColorSliderMode::Rgb),
            on_action,
        ))
        .child(preset_chip(
            "color-mode-hsl",
            "HSL",
            ui.slider_mode == ColorSliderMode::Hsl,
            false,
            theme,
            SettingsAction::SetColorSliderMode(ColorSliderMode::Hsl),
            on_action,
        ));

    // Channel sliders (RGB or HSL)
    let sliders = match ui.slider_mode {
        ColorSliderMode::Rgb => render_rgb_sliders(slot, current, theme, on_action),
        ColorSliderMode::Hsl => {
            let hsl = if hsl_to_rgb(ui.cached_hsl) == current {
                ui.cached_hsl
            } else {
                rgb_to_hsl(current)
            };
            render_hsl_sliders(slot, hsl, theme, on_action)
        }
    };

    // Quick curated 16-swatch picker (2 rows x 8)
    let swatches = curated_swatches(&theme.theme);
    let mut swatch_rows = div().w_full().flex().flex_col().gap(px(4.0));
    for (row_idx, chunk) in swatches.chunks(8).enumerate() {
        let mut srow = div().w_full().flex().items_center().gap(px(4.0));
        for (col_idx, &sw_color) in chunk.iter().enumerate() {
            let cb_sw = on_action.clone();
            let is_match = sw_color == current;
            srow = srow.child(
                div()
                    .id(format!("quick-swatch-{row_idx}-{col_idx}"))
                    .flex_1()
                    .h(px(18.0))
                    .rounded(px(4.0))
                    .bg(rgb_to_hsla(sw_color, 1.0))
                    .border_1()
                    .border_color(if is_match {
                        theme.accent
                    } else {
                        hairline_border(theme)
                    })
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .on_click(move |_, window, cx| {
                        cb_sw(
                            SettingsAction::SetThemeColor {
                                slot,
                                color: sw_color,
                            },
                            window,
                            cx,
                        );
                    }),
            );
        }
        swatch_rows = swatch_rows.child(srow);
    }

    div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(control_bg(theme))
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .child(slot.label()),
                )
                .child(header_right),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(hex_field)
                .child(mode_toggle),
        )
        .child(sliders)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .child("QUICK SWATCHES"),
                )
                .child(swatch_rows),
        )
        .into_any_element()
}

fn render_rgb_sliders(
    slot: ColorSlotId,
    current: RgbColor,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let r_row = render_gradient_channel_slider(
        "r",
        "R",
        format!("{}", current.r),
        current.r as f32 / 255.0,
        RgbColor::new(current.r.saturating_sub(1), current.g, current.b),
        RgbColor::new(current.r.saturating_add(1), current.g, current.b),
        |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(v, current.g, current.b)
        },
        slot,
        theme,
        on_action,
    );
    let g_row = render_gradient_channel_slider(
        "g",
        "G",
        format!("{}", current.g),
        current.g as f32 / 255.0,
        RgbColor::new(current.r, current.g.saturating_sub(1), current.b),
        RgbColor::new(current.r, current.g.saturating_add(1), current.b),
        |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(current.r, v, current.b)
        },
        slot,
        theme,
        on_action,
    );
    let b_row = render_gradient_channel_slider(
        "b",
        "B",
        format!("{}", current.b),
        current.b as f32 / 255.0,
        RgbColor::new(current.r, current.g, current.b.saturating_sub(1)),
        RgbColor::new(current.r, current.g, current.b.saturating_add(1)),
        |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(current.r, current.g, v)
        },
        slot,
        theme,
        on_action,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(r_row)
        .child(g_row)
        .child(b_row)
        .into_any_element()
}

fn render_hsl_sliders(
    slot: ColorSlotId,
    hsl: HslColor,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let h_row = render_gradient_channel_slider(
        "h",
        "H",
        format!("{:.0}°", hsl.h),
        (hsl.h / 360.0).clamp(0.0, 1.0),
        hsl_to_rgb(HslColor::new((hsl.h - 5.0).rem_euclid(360.0), hsl.s.max(10.0), hsl.l)),
        hsl_to_rgb(HslColor::new((hsl.h + 5.0).rem_euclid(360.0), hsl.s.max(10.0), hsl.l)),
        |t| hsl_to_rgb(HslColor::new(t * 360.0, hsl.s.max(40.0), hsl.l.clamp(15.0, 85.0))),
        slot,
        theme,
        on_action,
    );
    let s_row = render_gradient_channel_slider(
        "s",
        "S",
        format!("{:.0}%", hsl.s),
        (hsl.s / 100.0).clamp(0.0, 1.0),
        hsl_to_rgb(HslColor::new(hsl.h, (hsl.s - 2.0).clamp(0.0, 100.0), hsl.l)),
        hsl_to_rgb(HslColor::new(hsl.h, (hsl.s + 2.0).clamp(0.0, 100.0), hsl.l)),
        |t| hsl_to_rgb(HslColor::new(hsl.h, t * 100.0, hsl.l)),
        slot,
        theme,
        on_action,
    );
    let l_row = render_gradient_channel_slider(
        "l",
        "L",
        format!("{:.0}%", hsl.l),
        (hsl.l / 100.0).clamp(0.0, 1.0),
        hsl_to_rgb(HslColor::new(hsl.h, hsl.s, (hsl.l - 2.0).clamp(0.0, 100.0))),
        hsl_to_rgb(HslColor::new(hsl.h, hsl.s, (hsl.l + 2.0).clamp(0.0, 100.0))),
        |t| hsl_to_rgb(HslColor::new(hsl.h, hsl.s, t * 100.0)),
        slot,
        theme,
        on_action,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(h_row)
        .child(s_row)
        .child(l_row)
        .into_any_element()
}

/// Interactive 24-segment gradient bar slider with `-` / `+` fine steppers and live numeric readout.
#[allow(clippy::too_many_arguments)]
fn render_gradient_channel_slider(
    key: &'static str,
    label: &'static str,
    readout: String,
    normalized: f32,
    dec_color: RgbColor,
    inc_color: RgbColor,
    sample_at: impl Fn(f32) -> RgbColor,
    slot: ColorSlotId,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let active_step = ((normalized.clamp(0.0, 1.0)) * (SLIDER_STEPS - 1) as f32).round() as usize;

    let mut track = div()
        .flex_1()
        .h(px(16.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .border_1()
        .border_color(hairline_border(theme))
        .flex()
        .items_center();

    for step in 0..SLIDER_STEPS {
        let t = step as f32 / (SLIDER_STEPS - 1) as f32;
        let stop_color = sample_at(t);
        let is_thumb = step == active_step;
        let cb = on_action.clone();

        let mut slice = div()
            .id(format!("color-slider-{key}-{step}"))
            .flex_1()
            .h_full()
            .bg(rgb_to_hsla(stop_color, 1.0))
            .cursor_pointer()
            .on_click(move |_, window, cx| {
                cb(
                    SettingsAction::SetThemeColor {
                        slot,
                        color: stop_color,
                    },
                    window,
                    cx,
                );
            });

        if is_thumb {
            let thumb_fg = contrasting_label_rgb(stop_color);
            slice = slice
                .border_2()
                .border_color(rgb_to_hsla(thumb_fg, 0.95));
        }
        track = track.child(slice);
    }

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .w(px(14.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(step_button(
            format!("color-step-dec-{key}"),
            "−",
            false,
            theme,
            SettingsAction::SetThemeColor {
                slot,
                color: dec_color,
            },
            on_action,
        ))
        .child(track)
        .child(step_button(
            format!("color-step-inc-{key}"),
            "+",
            false,
            theme,
            SettingsAction::SetThemeColor {
                slot,
                color: inc_color,
            },
            on_action,
        ))
        .child(
            div()
                .w(px(34.0))
                .flex()
                .justify_end()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(readout),
        )
        .into_any_element()
}

/// Renders a 2-column token swatch list for UI Chrome or Terminal Core slots.
fn render_token_grid(
    heading: &'static str,
    slots: &[ColorSlotId],
    selected: ColorSlotId,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let mut rows = div().w_full().flex().flex_col().gap(px(6.0));
    for pair in slots.chunks(2) {
        let mut row = div().w_full().flex().items_center().gap(px(6.0));
        for &slot in pair {
            row = row.child(render_color_slot_chip(
                slot,
                slot == selected,
                theme,
                on_action,
            ));
        }
        if pair.len() == 1 {
            row = row.child(div().flex_1());
        }
        rows = rows.child(row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(section_header(heading, None, theme))
        .child(rows)
        .into_any_element()
}

fn render_color_slot_chip(
    slot: ColorSlotId,
    is_selected: bool,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let color = slot.read_from(&theme.theme);
    let cb = on_action.clone();
    let bg = if is_selected {
        accent_soft_bg(theme)
    } else {
        control_bg(theme)
    };
    let border = if is_selected {
        theme.accent
    } else {
        hairline_border(theme)
    };
    let hover_bg = rgb_to_hsla(theme.theme.colors.elevated, 0.96);

    div()
        .id(format!("slot-chip-{}", slot.id_slug()))
        .flex_1()
        .min_w(px(0.0))
        .px(px(7.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(bg)
        .border_1()
        .border_color(border)
        .flex()
        .items_center()
        .gap(px(7.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            cb(SettingsAction::SelectColorSlot(slot), window, cx);
        })
        .child(
            div()
                .w(px(18.0))
                .h(px(18.0))
                .rounded(px(4.0))
                .bg(rgb_to_hsla(color, 1.0))
                .border_1()
                .border_color(hairline_border(theme)),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .truncate()
                        .child(slot.label()),
                )
                .child(
                    div()
                        .text_size(px(9.5))
                        .text_color(theme.text_muted)
                        .child(color.to_hex()),
                ),
        )
        .into_any_element()
}

/// Renders the 2x8 ANSI 16-color swatch grid (Normal 0–7, Bright 8–15).
fn render_ansi_matrix(
    selected: ColorSlotId,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let normal_row = render_ansi_row(&ColorSlotId::ANSI_NORMAL, selected, theme, on_action);
    let bright_row = render_ansi_row(&ColorSlotId::ANSI_BRIGHT, selected, theme, on_action);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_header(
            "ANSI 16-COLOR PALETTE",
            Some("Normal 0–7 · Bright 8–15".into()),
            theme,
        ))
        .child(normal_row)
        .child(bright_row)
        .into_any_element()
}

fn render_ansi_row(
    slots: &[ColorSlotId; 8],
    selected: ColorSlotId,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let mut row = div().w_full().flex().items_center().gap(px(5.0));
    for &slot in slots {
        let color = slot.read_from(&theme.theme);
        let idx = match slot {
            ColorSlotId::Ansi(i) => i,
            _ => 0,
        };
        let label_fg = contrasting_label_rgb(color);
        let is_selected = slot == selected;
        let cb = on_action.clone();

        row = row.child(
            div()
                .id(format!("ansi-cell-{idx}"))
                .flex_1()
                .h(px(28.0))
                .rounded(px(6.0))
                .bg(rgb_to_hsla(color, 1.0))
                .border_2()
                .border_color(if is_selected {
                    theme.accent
                } else {
                    rgb_to_hsla(color, 0.0)
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb_to_hsla(label_fg, 0.92))
                .cursor_pointer()
                .hover(|s| s.opacity(0.88))
                .on_click(move |_, window, cx| {
                    cb(SettingsAction::SelectColorSlot(slot), window, cx);
                })
                .child(format!("{idx}")),
        );
    }
    row.into_any_element()
}
