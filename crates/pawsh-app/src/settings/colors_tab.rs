//! `Colors` tab: quiet inline Color Editor (Hex input, RGB/HSL continuous gradient sliders,
//! before/after swatch, WCAG contrast pill, harmony swatches) paired with clean borderless
//! UI Chrome (10), Terminal Core (6), and 16-color ANSI token lists.

use super::color_math::{
    HslColor, contrast_ratio, contrasting_label_rgb, curated_swatches, hsl_to_rgb, rgb_to_hsl,
    wcag_grade,
};
use super::state::{
    ColorSliderMode, ColorSlotId, SettingsAction, SettingsCallback, SettingsInputFocus,
    SettingsUiState,
};
use super::widgets::{
    continuous_gradient_slider, quiet_icon_button, section_divider, section_header,
    segmented_option,
};
use crate::icons::{ICON_SM, IconName};
use crate::motion::{DURATION_FAST, animate_fade_in};
use crate::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::RgbColor;

/// Renders the refined `Colors` tab inside the Settings slide-over panel.
pub fn render_colors_tab(
    ui: &SettingsUiState,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(14.0))
        .child(render_inline_color_editor(ui, theme, on_action))
        .child(section_divider(theme))
        .child(render_ansi_matrix(ui.selected_slot, theme, on_action))
        .child(section_divider(theme))
        .child(render_token_grid(
            "TERMINAL CORE",
            &ColorSlotId::TERMINAL_CORE,
            ui.selected_slot,
            theme,
            on_action,
        ))
        .child(section_divider(theme))
        .child(render_token_grid(
            "UI CHROME",
            &ColorSlotId::UI_CHROME,
            ui.selected_slot,
            theme,
            on_action,
        ))
        .into_any_element()
}

/// Compact frosted inline color editor with smooth fade transition on slot change,
/// Hex input, RGB/HSL segmented toggle, sleek continuous 6px gradient sliders,
/// harmony swatches, before/after comparison, and WCAG contrast badge.
fn render_inline_color_editor(
    ui: &SettingsUiState,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let slot = ui.selected_slot;
    let current = slot.read_from(&theme.theme);
    let original = ui.original_slot_color.unwrap_or(current);
    let changed = current != original;

    // Optional quiet WCAG contrast badge for text/fg tokens
    let contrast_badge = slot.contrast_background(&theme.theme).map(|bg_ref| {
        let ratio = contrast_ratio(current, bg_ref);
        let grade = wcag_grade(ratio);
        let fg = if ratio >= 4.5 {
            theme.success
        } else if ratio >= 3.0 {
            theme.warning
        } else {
            theme.danger
        };
        div()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .bg(theme.pill_bg)
            .text_size(px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(format!("{ratio:.1}:1 {grade}"))
    });

    // Header right: contrast pill + circular before/after split preview + subtle Revert icon
    let mut header_right = div().flex().items_center().gap(px(6.0));
    if let Some(badge) = contrast_badge {
        header_right = header_right.child(badge);
    }

    let before_after = div()
        .h(px(18.0))
        .rounded(px(5.0))
        .overflow_hidden()
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .child(div().w(px(18.0)).h_full().bg(rgb_to_hsla(original, 1.0)))
        .child(div().w(px(18.0)).h_full().bg(rgb_to_hsla(current, 1.0)));
    header_right = header_right.child(before_after);

    if changed {
        header_right = header_right.child(quiet_icon_button(
            "color-editor-revert",
            IconName::RotateCcw,
            ICON_SM,
            22.0,
            false,
            theme,
            SettingsAction::SetThemeColor {
                slot,
                color: original,
            },
            on_action,
        ));
    }

    // Hex input + segmented RGB/HSL switch
    let hex_focused = ui.input_focus == SettingsInputFocus::HexColor;
    let hex_border = if ui.hex_invalid {
        theme.danger
    } else if hex_focused {
        theme.accent
    } else {
        theme.subtle_border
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
        .px(px(9.0))
        .rounded(px(6.0))
        .bg(theme.control_bg)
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
                .child(if hex_focused { "Enter" } else { "HEX" }),
        );

    let mode_switch = div()
        .w(px(104.0))
        .p(px(2.0))
        .rounded(px(7.0))
        .bg(theme.control_bg)
        .flex()
        .items_center()
        .gap(px(2.0))
        .child(segmented_option(
            "color-mode-rgb",
            "RGB",
            None,
            ui.slider_mode == ColorSliderMode::Rgb,
            theme,
            SettingsAction::SetColorSliderMode(ColorSliderMode::Rgb),
            on_action,
        ))
        .child(segmented_option(
            "color-mode-hsl",
            "HSL",
            None,
            ui.slider_mode == ColorSliderMode::Hsl,
            theme,
            SettingsAction::SetColorSliderMode(ColorSliderMode::Hsl),
            on_action,
        ));

    // Sleek continuous 6px sliders (RGB or HSL)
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

    // Compact curated 16-swatch strip (2 quiet rows of 8 rounded pills)
    let swatches = curated_swatches(&theme.theme);
    let mut swatch_rows = div().w_full().flex().flex_col().gap(px(4.0));
    for (row_idx, chunk) in swatches.chunks(8).enumerate() {
        let mut srow = div().w_full().flex().items_center().gap(px(5.0));
        for (col_idx, &sw_color) in chunk.iter().enumerate() {
            let cb_sw = on_action.clone();
            let is_match = sw_color == current;
            srow = srow.child(
                div()
                    .id(format!("quick-swatch-{row_idx}-{col_idx}"))
                    .flex_1()
                    .h(px(16.0))
                    .rounded(px(4.0))
                    .bg(rgb_to_hsla(sw_color, 1.0))
                    .border_1()
                    .border_color(if is_match {
                        theme.accent
                    } else {
                        theme.subtle_border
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

    let card = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.5))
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
                .child(mode_switch),
        )
        .child(sliders)
        .child(swatch_rows);

    animate_fade_in(
        format!("color-editor-slot-{}", slot.id_slug()),
        DURATION_FAST,
        card,
    )
    .into_any_element()
}

fn render_rgb_sliders(
    slot: ColorSlotId,
    current: RgbColor,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let r_row = render_channel_row(
        "r",
        "R",
        format!("{}", current.r),
        current.r as f32 / 255.0,
        current,
        RgbColor::new(current.r.saturating_sub(1), current.g, current.b),
        RgbColor::new(current.r.saturating_add(1), current.g, current.b),
        move |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(v, current.g, current.b)
        },
        slot,
        theme,
        on_action,
    );
    let g_row = render_channel_row(
        "g",
        "G",
        format!("{}", current.g),
        current.g as f32 / 255.0,
        current,
        RgbColor::new(current.r, current.g.saturating_sub(1), current.b),
        RgbColor::new(current.r, current.g.saturating_add(1), current.b),
        move |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(current.r, v, current.b)
        },
        slot,
        theme,
        on_action,
    );
    let b_row = render_channel_row(
        "b",
        "B",
        format!("{}", current.b),
        current.b as f32 / 255.0,
        current,
        RgbColor::new(current.r, current.g, current.b.saturating_sub(1)),
        RgbColor::new(current.r, current.g, current.b.saturating_add(1)),
        move |t| {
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
        .gap(px(4.0))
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
    let current = hsl_to_rgb(hsl);
    let h_row = render_channel_row(
        "h",
        "H",
        format!("{:.0}°", hsl.h),
        (hsl.h / 360.0).clamp(0.0, 1.0),
        hsl_to_rgb(HslColor::new(hsl.h, 85.0, 55.0)),
        hsl_to_rgb(HslColor::new(
            (hsl.h - 4.0).rem_euclid(360.0),
            hsl.s.max(10.0),
            hsl.l,
        )),
        hsl_to_rgb(HslColor::new(
            (hsl.h + 4.0).rem_euclid(360.0),
            hsl.s.max(10.0),
            hsl.l,
        )),
        move |t| hsl_to_rgb(HslColor::new(t * 360.0, hsl.s.max(45.0), hsl.l.clamp(18.0, 82.0))),
        slot,
        theme,
        on_action,
    );
    let s_row = render_channel_row(
        "s",
        "S",
        format!("{:.0}%", hsl.s),
        (hsl.s / 100.0).clamp(0.0, 1.0),
        current,
        hsl_to_rgb(HslColor::new(hsl.h, (hsl.s - 2.0).clamp(0.0, 100.0), hsl.l)),
        hsl_to_rgb(HslColor::new(hsl.h, (hsl.s + 2.0).clamp(0.0, 100.0), hsl.l)),
        move |t| hsl_to_rgb(HslColor::new(hsl.h, t * 100.0, hsl.l)),
        slot,
        theme,
        on_action,
    );
    let l_row = render_channel_row(
        "l",
        "L",
        format!("{:.0}%", hsl.l),
        (hsl.l / 100.0).clamp(0.0, 1.0),
        current,
        hsl_to_rgb(HslColor::new(hsl.h, hsl.s, (hsl.l - 2.0).clamp(0.0, 100.0))),
        hsl_to_rgb(HslColor::new(hsl.h, hsl.s, (hsl.l + 2.0).clamp(0.0, 100.0))),
        move |t| hsl_to_rgb(HslColor::new(hsl.h, hsl.s, t * 100.0)),
        slot,
        theme,
        on_action,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(h_row)
        .child(s_row)
        .child(l_row)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_channel_row(
    key: &'static str,
    label: &'static str,
    readout: String,
    normalized: f32,
    thumb_color: RgbColor,
    dec_color: RgbColor,
    inc_color: RgbColor,
    sample_at: impl Fn(f32) -> RgbColor + Copy + 'static,
    slot: ColorSlotId,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let slider = continuous_gradient_slider(
        key,
        normalized,
        thumb_color,
        sample_at,
        move |t| SettingsAction::SetThemeColor {
            slot,
            color: sample_at(t),
        },
        theme,
        on_action,
    );

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .w(px(14.0))
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(label),
        )
        .child(quiet_icon_button(
            format!("color-step-dec-{key}"),
            IconName::Minimize,
            12.0,
            20.0,
            false,
            theme,
            SettingsAction::SetThemeColor {
                slot,
                color: dec_color,
            },
            on_action,
        ))
        .child(slider)
        .child(quiet_icon_button(
            format!("color-step-inc-{key}"),
            IconName::Plus,
            12.0,
            20.0,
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
                .w(px(32.0))
                .flex()
                .justify_end()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(readout),
        )
        .into_any_element()
}

/// Renders a clean borderless 2-column token list (no heavy box border around every row!).
fn render_token_grid(
    heading: &'static str,
    slots: &[ColorSlotId],
    selected: ColorSlotId,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let mut rows = div().w_full().flex().flex_col().gap(px(2.0));
    for pair in slots.chunks(2) {
        let mut row = div().w_full().flex().items_center().gap(px(4.0));
        for &slot in pair {
            row = row.child(render_borderless_token_row(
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
        .gap(px(6.0))
        .child(section_header(heading, None, theme))
        .child(rows)
        .into_any_element()
}

fn render_borderless_token_row(
    slot: ColorSlotId,
    is_selected: bool,
    theme: &ResolvedTheme,
    on_action: &SettingsCallback,
) -> AnyElement {
    let color = slot.read_from(&theme.theme);
    let cb = on_action.clone();
    let bg = if is_selected {
        theme.accent_subtle_bg
    } else {
        rgb_to_hsla(theme.theme.colors.surface, 0.0)
    };
    let hover_bg = if is_selected {
        theme.accent_subtle_bg
    } else {
        theme.control_hover_bg
    };

    div()
        .id(format!("slot-chip-{}", slot.id_slug()))
        .flex_1()
        .min_w(px(0.0))
        .px(px(6.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .bg(bg)
        .flex()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .hover(move |s| s.bg(hover_bg))
        .on_click(move |_, window, cx| {
            cb(SettingsAction::SelectColorSlot(slot), window, cx);
        })
        .child(
            div()
                .w(px(16.0))
                .h(px(16.0))
                .rounded(px(4.0))
                .flex_shrink_0()
                .bg(rgb_to_hsla(color, 1.0))
                .border_1()
                .border_color(if is_selected {
                    theme.accent
                } else {
                    theme.subtle_border
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(if is_selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_selected {
                            theme.accent
                        } else {
                            theme.text
                        })
                        .truncate()
                        .child(slot.label()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .child(color.to_hex()),
                ),
        )
        .into_any_element()
}

/// Renders the clean 2x8 ANSI 16-color swatch palette (Normal 0–7, Bright 8–15).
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
            "ANSI PALETTE",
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
                .h(px(26.0))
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
                .text_color(rgb_to_hsla(label_fg, 0.90))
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
