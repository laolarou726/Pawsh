//! `Colors` settings tab: live 32-slot Color Editor (Hex input, RGB/HSL continuous gradient
//! sliders, before/after swatch, WCAG AA/AAA contrast pill, 16 curated harmony swatches) paired
//! with 2×8 ANSI matrix, 6 Terminal Core tokens, and 10 UI Chrome tokens.

use crate::color_math::{
    HslColor, contrast_ratio, contrasting_label_rgb, curated_swatches, hsl_to_rgb, rgb_to_hsl,
    wcag_grade,
};
use crate::state::{ColorSliderMode, ColorSlotId, ThemesMessage, ThemesSharedState, ThemesUiState};
use crate::themes_tab::{render_system_accent_card, render_toast_banner};
use crate::{PLUGIN_ID, effective_motion};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{I18nSnapshot, RgbColor};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, ButtonVariant, Card, Divider, GradientSlider, IconButton, NumericStepper,
    SectionHeader, SegmentedControl, SegmentedItem, SelectableCard, SwatchPill, TextInput,
};
use pawsh_ui::{
    ControlSize, HostActionSink, ICON_SM, IconName, MotionExt, MotionPolicy, ResolvedTheme,
    SliderPickHandler, Tone, TransitionPreset, WhenExt, WorkspaceRenderView, rgb_to_hsla,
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
    let ct = &theme.components;
    let motion = effective_motion(view);
    let i18n = view.i18n.as_ref();
    let detected_accent = view.system_accent.or(shared.system_accent);

    let mut root = div().w_full().flex().flex_col().gap(px(14.0));
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), theme, motion, sink) {
        root = root.child(banner);
    }

    root.child(render_system_accent_card(
        "colors-system-accent",
        shared.use_system_accent,
        detected_accent,
        i18n,
        theme,
        motion,
        sink,
    ))
    .child(render_inline_color_editor(
        ui,
        shared.use_system_accent,
        view,
        motion,
        sink,
    ))
    .child(Divider::horizontal(ct))
    .child(render_ansi_matrix(
        ui.selected_slot,
        i18n,
        theme,
        motion,
        sink,
    ))
    .child(Divider::horizontal(ct))
    .child(render_token_grid(
        i18n.t("themes.colors.section.terminal_core").into_owned(),
        "term-slot",
        &ColorSlotId::TERMINAL_CORE,
        ui.selected_slot,
        view,
        motion,
        sink,
    ))
    .child(Divider::horizontal(ct))
    .child(render_token_grid(
        i18n.t("themes.colors.section.ui_chrome").into_owned(),
        "ui-slot",
        &ColorSlotId::UI_CHROME,
        ui.selected_slot,
        view,
        motion,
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
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let slot = ui.selected_slot;
    let current = slot.read_from(&theme.palette);
    let original = ui.original_slot_color.unwrap_or(current);
    let changed = current != original;

    // Optional quiet WCAG AA/AAA contrast badge for text/fg tokens
    let contrast_badge = slot.contrast_background(&theme.palette).map(|bg_ref| {
        let ratio = contrast_ratio(current, bg_ref);
        let grade = wcag_grade(ratio);
        let tone = if ratio >= 4.5 {
            Tone::Success
        } else if ratio >= 3.0 {
            Tone::Warning
        } else {
            Tone::Danger
        };
        Badge::new(format!("{ratio:.1}:1 {grade}"), ct)
            .tone(tone)
            .size(ControlSize::Xs)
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
        .border_color(ct.border_subtle)
        .flex()
        .child(div().w(px(18.0)).h_full().bg(rgb_to_hsla(original, 1.0)))
        .child(div().w(px(18.0)).h_full().bg(rgb_to_hsla(current, 1.0)));
    header_right = header_right.child(before_after);

    if changed {
        header_right = header_right.child(
            IconButton::new("color-editor-revert", IconName::RotateCcw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.t("themes.tooltip.revert_color").into_owned())
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    ThemesMessage::SetThemeColor {
                        slot,
                        color: original,
                    },
                )),
        );
    }

    // Hex TextInput (animated focus ring + policy-aware caret) + RGB/HSL SegmentedControl
    let hex_focused = ui.hex_focused;
    let hex_value = if hex_focused || !ui.hex_input.is_empty() {
        ui.hex_input.clone()
    } else {
        current.to_hex()
    };
    let hex_hint = if hex_focused {
        view.t("themes.colors.enter").into_owned()
    } else {
        view.t("themes.colors.hex").into_owned()
    };
    let hex_hint_tone = if ui.hex_invalid {
        Tone::Danger
    } else if hex_focused {
        Tone::Accent
    } else {
        Tone::Neutral
    };

    let sink_hex_focus = Rc::clone(sink);
    let hex_field = div().flex_1().min_w(px(0.0)).child(
        TextInput::new("color-editor-hex-input", hex_value, ct)
            .focused(hex_focused)
            .invalid(ui.hex_invalid)
            .monospace(true)
            .size(ControlSize::Md)
            .trailing(
                Badge::new(hex_hint, ct)
                    .tone(hex_hint_tone)
                    .size(ControlSize::Xs),
            )
            .motion(motion)
            .on_focus(move |window, cx| {
                sink_hex_focus(
                    HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SetHexFocus(!hex_focused)),
                    window,
                    cx,
                );
            }),
    );

    let mode_switch = div().w(px(116.0)).flex_shrink_0().child(
        SegmentedControl::new(
            "color-mode-segmented",
            vec![
                SegmentedItem::new("RGB").on_select(dispatch_msg(
                    sink,
                    ThemesMessage::SetColorSliderMode(ColorSliderMode::Rgb),
                )),
                SegmentedItem::new("HSL").on_select(dispatch_msg(
                    sink,
                    ThemesMessage::SetColorSliderMode(ColorSliderMode::Hsl),
                )),
            ],
            usize::from(ui.slider_mode == ColorSliderMode::Hsl),
            ct,
        )
        .size(ControlSize::Sm)
        .motion(motion),
    );

    // Continuous 6px gradient sliders (RGB or HSL)
    let sliders = match ui.slider_mode {
        ColorSliderMode::Rgb => render_rgb_sliders(slot, current, view, motion, sink),
        ColorSliderMode::Hsl => {
            let hsl = if hsl_to_rgb(ui.cached_hsl) == current {
                ui.cached_hsl
            } else {
                rgb_to_hsl(current)
            };
            render_hsl_sliders(slot, hsl, view, motion, sink)
        }
    };

    // Curated 16-swatch strip (2 rows of 8 SwatchPills with animated active check pop-in)
    let swatches = curated_swatches(&theme.palette);
    let mut swatch_rows = div().w_full().flex().flex_col().gap(px(5.0));
    for (row_idx, chunk) in swatches.chunks(8).enumerate() {
        let mut srow = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        for (col_idx, &sw_color) in chunk.iter().enumerate() {
            let sink_sw = Rc::clone(sink);
            let is_match = sw_color == current;
            let swatch_idx = row_idx * 8 + col_idx;
            srow = srow.child(
                SwatchPill::new(
                    ("quick-swatch", swatch_idx),
                    rgb_to_hsla(sw_color, 1.0),
                    is_match,
                    ct,
                )
                .check_icon(IconName::Check)
                .motion(motion)
                .on_click(move |window, cx| {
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

    let mut content = div().w_full().flex().flex_col().gap(px(10.0)).child(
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
        content = content.child(
            Banner::new(
                "colors-system-accent-hint",
                view.t("themes.system_accent.editing_hint").into_owned(),
                ct,
            )
            .tone(Tone::Accent)
            .icon(IconName::Sparkles)
            .motion(motion),
        );
    }

    content = content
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

    div()
        .w_full()
        .child(Card::new(ct).padding(10.0).motion(motion).child(content))
        .motion_enter(
            ("color-editor-slot", slot.as_index()),
            &motion,
            TransitionPreset::Fade,
        )
}

fn render_rgb_sliders(
    slot: ColorSlotId,
    current: RgbColor,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let r_row = render_channel_row(
        "color-slider-r",
        "color-stepper-r",
        "R",
        format!("{}", current.r),
        current.r as f32 / 255.0,
        current,
        current.r > 0,
        current.r < 255,
        RgbColor::new(current.r.saturating_sub(1), current.g, current.b),
        RgbColor::new(current.r.saturating_add(1), current.g, current.b),
        move |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(v, current.g, current.b)
        },
        slot,
        view,
        motion,
        sink,
    );
    let g_row = render_channel_row(
        "color-slider-g",
        "color-stepper-g",
        "G",
        format!("{}", current.g),
        current.g as f32 / 255.0,
        current,
        current.g > 0,
        current.g < 255,
        RgbColor::new(current.r, current.g.saturating_sub(1), current.b),
        RgbColor::new(current.r, current.g.saturating_add(1), current.b),
        move |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(current.r, v, current.b)
        },
        slot,
        view,
        motion,
        sink,
    );
    let b_row = render_channel_row(
        "color-slider-b",
        "color-stepper-b",
        "B",
        format!("{}", current.b),
        current.b as f32 / 255.0,
        current,
        current.b > 0,
        current.b < 255,
        RgbColor::new(current.r, current.g, current.b.saturating_sub(1)),
        RgbColor::new(current.r, current.g, current.b.saturating_add(1)),
        move |t| {
            let v = (t * 255.0).round().clamp(0.0, 255.0) as u8;
            RgbColor::new(current.r, current.g, v)
        },
        slot,
        view,
        motion,
        sink,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(r_row)
        .child(g_row)
        .child(b_row)
        .into_any_element()
}

fn render_hsl_sliders(
    slot: ColorSlotId,
    hsl: HslColor,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let current = hsl_to_rgb(hsl);
    let h_row = render_channel_row(
        "color-slider-h",
        "color-stepper-h",
        "H",
        format!("{:.0}°", hsl.h),
        (hsl.h / 360.0).clamp(0.0, 1.0),
        hsl_to_rgb(HslColor::new(hsl.h, 85.0, 55.0)),
        true,
        true,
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
        view,
        motion,
        sink,
    );
    let s_row = render_channel_row(
        "color-slider-s",
        "color-stepper-s",
        "S",
        format!("{:.0}%", hsl.s),
        (hsl.s / 100.0).clamp(0.0, 1.0),
        current,
        hsl.s > 0.0,
        hsl.s < 100.0,
        hsl_to_rgb(HslColor::new(hsl.h, (hsl.s - 2.0).clamp(0.0, 100.0), hsl.l)),
        hsl_to_rgb(HslColor::new(hsl.h, (hsl.s + 2.0).clamp(0.0, 100.0), hsl.l)),
        move |t| hsl_to_rgb(HslColor::new(hsl.h, t * 100.0, hsl.l)),
        slot,
        view,
        motion,
        sink,
    );
    let l_row = render_channel_row(
        "color-slider-l",
        "color-stepper-l",
        "L",
        format!("{:.0}%", hsl.l),
        (hsl.l / 100.0).clamp(0.0, 1.0),
        current,
        hsl.l > 0.0,
        hsl.l < 100.0,
        hsl_to_rgb(HslColor::new(hsl.h, hsl.s, (hsl.l - 2.0).clamp(0.0, 100.0))),
        hsl_to_rgb(HslColor::new(hsl.h, hsl.s, (hsl.l + 2.0).clamp(0.0, 100.0))),
        move |t| hsl_to_rgb(HslColor::new(hsl.h, hsl.s, t * 100.0)),
        slot,
        view,
        motion,
        sink,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(h_row)
        .child(s_row)
        .child(l_row)
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_channel_row(
    slider_id: &'static str,
    stepper_id: &'static str,
    label: &'static str,
    readout: String,
    normalized: f32,
    thumb_color: RgbColor,
    can_dec: bool,
    can_inc: bool,
    dec_color: RgbColor,
    inc_color: RgbColor,
    sample_at: impl Fn(f32) -> RgbColor + Copy + 'static,
    slot: ColorSlotId,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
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
    let slider = GradientSlider::from_sampler(
        slider_id,
        normalized,
        rgb_to_hsla(thumb_color, 1.0),
        |t| rgb_to_hsla(sample_at(t), 1.0),
        ct,
        on_pick,
    )
    .motion(motion);

    let stepper = NumericStepper::new(stepper_id, readout, IconName::Minimize, IconName::Plus, ct)
        .size(ControlSize::Xs)
        .min_value_width(38.0)
        .can_decrement(can_dec)
        .can_increment(can_inc)
        .tooltips(
            view.t("themes.tooltip.decrease").into_owned(),
            view.t("themes.tooltip.increase").into_owned(),
        )
        .motion(motion)
        .on_decrement(dispatch_msg(
            sink,
            ThemesMessage::SetThemeColor {
                slot,
                color: dec_color,
            },
        ))
        .on_increment(dispatch_msg(
            sink,
            ThemesMessage::SetThemeColor {
                slot,
                color: inc_color,
            },
        ));

    div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(6.0))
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
        .child(slider)
        .child(stepper)
        .into_any_element()
}

/// Renders a clean 2-column token list backed by animated [`SelectableCard`]s.
fn render_token_grid(
    heading: String,
    id_prefix: &'static str,
    slots: &[ColorSlotId],
    selected: ColorSlotId,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let mut rows = div().w_full().flex().flex_col().gap(px(4.0));
    for (row_idx, pair) in slots.chunks(2).enumerate() {
        let mut row = div().w_full().flex().items_center().gap(px(6.0));
        for (col_idx, &slot) in pair.iter().enumerate() {
            row = row.child(render_token_card(
                id_prefix,
                row_idx * 2 + col_idx,
                slot,
                slot == selected,
                view,
                motion,
                sink,
            ));
        }
        if pair.len() == 1 {
            row = row.child(div().flex_1().min_w(px(0.0)));
        }
        rows = rows.child(row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(SectionHeader::new(heading, ct))
        .child(rows)
        .into_any_element()
}

fn render_token_card(
    id_prefix: &'static str,
    idx: usize,
    slot: ColorSlotId,
    is_selected: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let i18n = view.i18n.as_ref();
    let ct = &theme.components;
    let color = slot.read_from(&theme.palette);
    let sink_click = Rc::clone(sink);

    div()
        .flex_1()
        .min_w(px(0.0))
        .child(
            SelectableCard::new((id_prefix, idx), is_selected, ct)
                .padding(6.0)
                .radius(ct.radius_sm)
                .motion(motion)
                .on_click(move |window, cx| {
                    sink_click(
                        HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SelectColorSlot(slot)),
                        window,
                        cx,
                    );
                })
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w(px(16.0))
                                .h(px(16.0))
                                .rounded(px(4.0))
                                .flex_shrink_0()
                                .bg(rgb_to_hsla(color, 1.0))
                                .border_1()
                                .border_color(if is_selected {
                                    ct.accent
                                } else {
                                    ct.border_subtle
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
                        ),
                ),
        )
        .into_any_element()
}

/// Renders the clean 2×8 ANSI 16-color swatch palette (Normal 0–7, Bright 8–15).
fn render_ansi_matrix(
    selected: ColorSlotId,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let normal_row = render_ansi_row(&ColorSlotId::ANSI_NORMAL, selected, theme, motion, sink);
    let bright_row = render_ansi_row(&ColorSlotId::ANSI_BRIGHT, selected, theme, motion, sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(i18n.t("themes.colors.section.ansi").into_owned(), ct)
                .trailing(i18n.t("themes.colors.section.ansi_hint").into_owned()),
        )
        .child(normal_row)
        .child(bright_row)
        .into_any_element()
}

fn render_ansi_row(
    slots: &[ColorSlotId; 8],
    selected: ColorSlotId,
    theme: &ResolvedTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &theme.components;
    let allow_detent = !motion.effective_reduced_motion();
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
            .rounded(px(ct.radius_sm))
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
            .active(move |s| {
                if allow_detent {
                    s.relative().top(px(0.5))
                } else {
                    s
                }
            })
            .when(is_selected && motion.allows_animated_shadows(), |d| {
                d.shadow(ct.focus_halo_shadow(0.85))
            })
            .on_click(move |_, window, cx| {
                sink_click(
                    HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SelectColorSlot(slot)),
                    window,
                    cx,
                );
            })
            .child(format!("{idx}"));

        cell = if is_selected {
            cell.border_2().border_color(ct.accent)
        } else {
            cell.border_1().border_color(ct.border_subtle)
        };

        row = row.child(cell);
    }
    row.into_any_element()
}
