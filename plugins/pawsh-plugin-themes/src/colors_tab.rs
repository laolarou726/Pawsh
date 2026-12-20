//! `Colors` settings tab: live 32-slot Color Editor (Hex input, RGB/HSL continuous gradient
//! sliders, before/after swatch, WCAG AA/AAA contrast pill, 16 curated harmony swatches) paired
//! with 2×8 ANSI matrix, 6 Terminal Core tokens, and 10 UI Chrome tokens.

use crate::PLUGIN_ID;
use crate::color_math::{
    HslColor, contrast_ratio, contrasting_label_rgb, curated_swatches, hsl_to_rgb, rgb_to_hsl,
    wcag_grade,
};
use crate::state::{
    ColorSliderMode, ColorSlotId, ThemesMessage, ThemesSharedState, ThemesUiState,
};
use crate::themes_tab::{render_system_accent_card, render_toast_banner};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{I18nSnapshot, RgbColor};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, ICON_SM, IconName, ResolvedTheme, SliderPickHandler, WorkspaceRenderView,
    continuous_gradient_slider, quiet_icon_button, render_icon, rgb_to_hsla, section_divider,
    section_header, segmented_option,
};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: ThemesMessage,
) -> impl Fn(&mut gpui::Window, &mut gpui::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(
            HostAction::plugin_message(PLUGIN_ID, msg.clone()),
            window,
            cx,
        );
    }
}

/// Renders the `Colors` Preferences tab contributed by `pawsh.themes`.
pub fn render_colors_tab(
    ui: &ThemesUiState,
    shared: &ThemesSharedState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let detected_accent = view.system_accent.or(shared.system_accent);
    let mut root = div().w_full().flex().flex_col().gap(px(14.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), theme, sink) {
        root = root.child(banner);
    }

    root.child(render_system_accent_card(
        "colors-system-accent",
        shared.use_system_accent,
        detected_accent,
        i18n,
        theme,
        sink,
    ))
    .child(render_inline_color_editor(
        ui,
        shared.use_system_accent,
        view,
        sink,
    ))
    .child(section_divider(theme))
        .child(render_ansi_matrix(ui.selected_slot, i18n, theme, sink))
        .child(section_divider(theme))
        .child(render_token_grid(
            i18n.t("themes.colors.section.terminal_core").into_owned(),
            "term-slot",
            &ColorSlotId::TERMINAL_CORE,
            ui.selected_slot,
            i18n,
            theme,
            sink,
        ))
        .child(section_divider(theme))
        .child(render_token_grid(
            i18n.t("themes.colors.section.ui_chrome").into_owned(),
            "ui-slot",
            &ColorSlotId::UI_CHROME,
            ui.selected_slot,
            i18n,
            theme,
            sink,
        ))
        .into_any_element()
}

/// Compact frosted inline color editor with Hex input, RGB/HSL segmented toggle,
/// continuous 6px gradient sliders, 16 harmony swatches, before/after comparison, and WCAG pill.
fn render_inline_color_editor(
    ui: &ThemesUiState,
    use_system_accent: bool,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let slot = ui.selected_slot;
    let current = slot.read_from(&theme.palette);
    let original = ui.original_slot_color.unwrap_or(current);
    let changed = current != original;

    // Optional quiet WCAG AA/AAA contrast badge for text/fg tokens
    let contrast_badge = slot.contrast_background(&theme.palette).map(|bg_ref| {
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
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .bg(theme.pill_bg)
            .text_size(px(10.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(format!("{ratio:.1}:1 {grade}"))
    });

    // Header right: contrast pill + before/after split preview + Revert icon
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
    if let Some(badge) = contrast_badge {
        header_right = header_right.child(badge);
    }

    let before_after = div()
        .flex_shrink_0()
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
            dispatch_msg(
                sink,
                ThemesMessage::SetThemeColor {
                    slot,
                    color: original,
                },
            ),
        ));
    }

    // Hex input + segmented RGB/HSL switch
    let hex_focused = ui.hex_focused;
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

    let sink_hex_focus = Rc::clone(sink);
    let hex_field = div()
        .id("color-editor-hex-input")
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .h(px(28.0))
        .px(px(9.0))
        .rounded(px(6.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(hex_border)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(4.0))
        .cursor_text()
        .on_click(move |_, window, cx| {
            sink_hex_focus(
                HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SetHexFocus(!hex_focused)),
                window,
                cx,
            );
        })
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if ui.hex_invalid {
                    theme.danger
                } else {
                    theme.text
                })
                .whitespace_nowrap()
                .truncate()
                .child(hex_display),
        )
        .child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(10.0))
                .text_color(if hex_focused {
                    theme.accent
                } else {
                    theme.text_muted
                })
                .child(if hex_focused {
                    view.t("themes.colors.enter").into_owned()
                } else {
                    view.t("themes.colors.hex").into_owned()
                }),
        );

    let mode_switch = div()
        .w(px(104.0))
        .flex_shrink_0()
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
            dispatch_msg(sink, ThemesMessage::SetColorSliderMode(ColorSliderMode::Rgb)),
        ))
        .child(segmented_option(
            "color-mode-hsl",
            "HSL",
            None,
            ui.slider_mode == ColorSliderMode::Hsl,
            theme,
            dispatch_msg(sink, ThemesMessage::SetColorSliderMode(ColorSliderMode::Hsl)),
        ));

    // Continuous 6px gradient sliders (RGB or HSL)
    let sliders = match ui.slider_mode {
        ColorSliderMode::Rgb => render_rgb_sliders(slot, current, theme, sink),
        ColorSliderMode::Hsl => {
            let hsl = if hsl_to_rgb(ui.cached_hsl) == current {
                ui.cached_hsl
            } else {
                rgb_to_hsl(current)
            };
            render_hsl_sliders(slot, hsl, theme, sink)
        }
    };

    // Curated 16-swatch strip (2 rows of 8 with zero-alloc tuple ElementIds)
    let swatches = curated_swatches(&theme.palette);
    let mut swatch_rows = div().w_full().flex().flex_col().gap(px(4.0));
    for (row_idx, chunk) in swatches.chunks(8).enumerate() {
        let mut srow = div().w_full().flex().items_center().gap(px(5.0));
        for (col_idx, &sw_color) in chunk.iter().enumerate() {
            let sink_sw = Rc::clone(sink);
            let is_match = sw_color == current;
            let swatch_idx = row_idx * 8 + col_idx;
            srow = srow.child(
                div()
                    .id(("quick-swatch", swatch_idx))
                    .flex_1()
                    .min_w(px(0.0))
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
                        sink_sw(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ThemesMessage::SetThemeColor {
                                    slot,
                                    color: sw_color,
                                },
                            ),
                            window,
                            cx,
                        );
                    }),
            );
        }
        swatch_rows = swatch_rows.child(srow);
    }

    let mut card = div()
        .w_full()
        .overflow_hidden()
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
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text)
                        .whitespace_nowrap()
                        .truncate()
                        .child(view.t(slot.i18n_key()).into_owned()),
                )
                .child(header_right),
        );

    if slot == ColorSlotId::Accent && use_system_accent {
        card = card.child(
            div()
                .w_full()
                .overflow_hidden()
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(6.0))
                .bg(theme.accent_subtle_bg)
                .border_1()
                .border_color(rgb_to_hsla(theme.palette.colors.accent, 0.28))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(render_icon(IconName::Sparkles, ICON_SM, theme.accent))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(view.t("themes.system_accent.editing_hint").into_owned()),
                ),
        );
    }

    let card = card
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

    view.motion.wrap_fade_in(
        ("color-editor-slot", slot.as_index()),
        view.motion.fast_duration,
        view.reduce_motion,
        card,
    )
}

fn render_rgb_sliders(
    slot: ColorSlotId,
    current: RgbColor,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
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
        sink,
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
        sink,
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
        sink,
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
    sink: &HostActionSink,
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
        move |t| {
            hsl_to_rgb(HslColor::new(
                t * 360.0,
                hsl.s.max(45.0),
                hsl.l.clamp(18.0, 82.0),
            ))
        },
        slot,
        theme,
        sink,
    );
    let s_row = render_channel_row(
        "s",
        "S",
        format!("{:.0}%", hsl.s),
        (hsl.s / 100.0).clamp(0.0, 1.0),
        current,
        hsl_to_rgb(HslColor::new(
            hsl.h,
            (hsl.s - 2.0).clamp(0.0, 100.0),
            hsl.l,
        )),
        hsl_to_rgb(HslColor::new(
            hsl.h,
            (hsl.s + 2.0).clamp(0.0, 100.0),
            hsl.l,
        )),
        move |t| hsl_to_rgb(HslColor::new(hsl.h, t * 100.0, hsl.l)),
        slot,
        theme,
        sink,
    );
    let l_row = render_channel_row(
        "l",
        "L",
        format!("{:.0}%", hsl.l),
        (hsl.l / 100.0).clamp(0.0, 1.0),
        current,
        hsl_to_rgb(HslColor::new(
            hsl.h,
            hsl.s,
            (hsl.l - 2.0).clamp(0.0, 100.0),
        )),
        hsl_to_rgb(HslColor::new(
            hsl.h,
            hsl.s,
            (hsl.l + 2.0).clamp(0.0, 100.0),
        )),
        move |t| hsl_to_rgb(HslColor::new(hsl.h, hsl.s, t * 100.0)),
        slot,
        theme,
        sink,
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
    sink: &HostActionSink,
) -> AnyElement {
    let sink_slider = Rc::clone(sink);
    let on_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        sink_slider(
            HostAction::plugin_message(
                PLUGIN_ID,
                ThemesMessage::SetThemeColor {
                    slot,
                    color: sample_at(t),
                },
            ),
            window,
            cx,
        );
    });
    let slider = continuous_gradient_slider(key, normalized, thumb_color, sample_at, theme, on_pick);

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(5.0))
        .child(
            div()
                .w(px(14.0))
                .flex_shrink_0()
                .whitespace_nowrap()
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
            dispatch_msg(
                sink,
                ThemesMessage::SetThemeColor {
                    slot,
                    color: dec_color,
                },
            ),
        ))
        .child(slider)
        .child(quiet_icon_button(
            format!("color-step-inc-{key}"),
            IconName::Plus,
            12.0,
            20.0,
            false,
            theme,
            dispatch_msg(
                sink,
                ThemesMessage::SetThemeColor {
                    slot,
                    color: inc_color,
                },
            ),
        ))
        .child(
            div()
                .w(px(38.0))
                .flex_shrink_0()
                .whitespace_nowrap()
                .flex()
                .justify_end()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(readout),
        )
        .into_any_element()
}

/// Renders a clean borderless 2-column token list with zero-alloc tuple `ElementId`s.
fn render_token_grid(
    heading: String,
    id_prefix: &'static str,
    slots: &[ColorSlotId],
    selected: ColorSlotId,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let mut rows = div().w_full().flex().flex_col().gap(px(2.0));
    for (row_idx, pair) in slots.chunks(2).enumerate() {
        let mut row = div().w_full().flex().items_center().gap(px(4.0));
        for (col_idx, &slot) in pair.iter().enumerate() {
            row = row.child(render_borderless_token_row(
                id_prefix,
                row_idx * 2 + col_idx,
                slot,
                slot == selected,
                i18n,
                theme,
                sink,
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
    id_prefix: &'static str,
    idx: usize,
    slot: ColorSlotId,
    is_selected: bool,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let color = slot.read_from(&theme.palette);
    let sink_click = Rc::clone(sink);
    let bg = if is_selected {
        theme.accent_subtle_bg
    } else {
        rgb_to_hsla(theme.palette.colors.surface, 0.0)
    };
    let hover_bg = if is_selected {
        theme.accent_subtle_bg
    } else {
        theme.control_hover_bg
    };

    div()
        .id((id_prefix, idx))
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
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
            sink_click(
                HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SelectColorSlot(slot)),
                window,
                cx,
            );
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
                        .child(i18n.t(slot.i18n_key()).into_owned()),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(theme.text_muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(color.to_hex()),
                ),
        )
        .into_any_element()
}

/// Renders the clean 2×8 ANSI 16-color swatch palette (Normal 0–7, Bright 8–15).
fn render_ansi_matrix(
    selected: ColorSlotId,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    sink: &HostActionSink,
) -> AnyElement {
    let normal_row = render_ansi_row(&ColorSlotId::ANSI_NORMAL, selected, theme, sink);
    let bright_row = render_ansi_row(&ColorSlotId::ANSI_BRIGHT, selected, theme, sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(section_header(
            i18n.t("themes.colors.section.ansi").into_owned(),
            Some(i18n.t("themes.colors.section.ansi_hint").into_owned().into()),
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
    sink: &HostActionSink,
) -> AnyElement {
    let mut row = div().w_full().flex().items_center().gap(px(5.0));
    for &slot in slots {
        let color = slot.read_from(&theme.palette);
        let idx = match slot {
            ColorSlotId::Ansi(i) => i,
            _ => 0,
        };
        let label_fg = contrasting_label_rgb(color);
        let is_selected = slot == selected;
        let sink_click = Rc::clone(sink);

        let mut cell = div()
            .id(("ansi-cell", idx as usize))
            .flex_1()
            .min_w(px(0.0))
            .h(px(26.0))
            .rounded(px(6.0))
            .bg(rgb_to_hsla(color, 1.0))
            .flex()
            .items_center()
            .justify_center()
            .whitespace_nowrap()
            .text_size(px(10.5))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb_to_hsla(label_fg, 0.90))
            .cursor_pointer()
            .hover(|s| s.opacity(0.88))
            .on_click(move |_, window, cx| {
                sink_click(
                    HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SelectColorSlot(slot)),
                    window,
                    cx,
                );
            })
            .child(format!("{idx}"));

        cell = if is_selected {
            cell.border_2().border_color(theme.accent)
        } else {
            cell.border_1().border_color(theme.subtle_border)
        };

        row = row.child(cell);
    }
    row.into_any_element()
}
