//! `Colors` settings tab: live 32-slot Color Editor (Hex input, RGB/HSL continuous gradient
//! sliders, before/after swatch, WCAG AA/AAA contrast pill, 16 curated harmony swatches) paired
//! with 2×8 ANSI matrix, 6 Terminal Core tokens, and 10 UI Chrome tokens.

use crate::color_math::{
    HslColor, contrast_ratio, contrasting_label_rgb, curated_swatches, hsl_to_rgb, rgb_to_hsl,
    wcag_grade,
};
use crate::i18n::ThemesKey;
use crate::state::{ColorSliderMode, ColorSlotId, ThemesMessage, ThemesSharedState, ThemesUiState};
use crate::themes_tab::{render_system_accent_card, render_toast_banner, swatch_dot_border};
use crate::{PLUGIN_ID, effective_motion};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::{I18nSnapshot, RgbColor};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, ButtonVariant, Card, CardRow, Divider, GradientSlider, IconButton,
    NumericStepper, SectionHeader, SegmentedControl, SegmentedItem, SelectableCard, SwatchPill,
    TextInput, TooltipView,
};
use pawsh_ui::motion::{lerp_f32, with_hover_motion};
use pawsh_ui::{
    ControlSize, HostActionSink, I18nUiExt, ICON_SM, IconName, MotionExt, MotionPolicy,
    ResolvedTheme, SliderPickHandler, TextEditState, Tone, TransitionPreset, WhenExt,
    WorkspaceRenderView, rgb_to_hsla,
};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: ThemesMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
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
    if let Some(banner) = render_toast_banner(ui.toast_message.as_ref(), i18n, theme, motion, sink)
    {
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
    .child(render_terminal_preview_strip(i18n, theme))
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
        i18n.msg_shared(ThemesKey::ColorsSectionTerminalCore),
        "term-slot",
        &ColorSlotId::TERMINAL_CORE,
        ui.selected_slot,
        view,
        motion,
        sink,
    ))
    .child(Divider::horizontal(ct))
    .child(render_token_grid(
        i18n.msg_shared(ThemesKey::ColorsSectionUiChrome),
        "ui-slot",
        &ColorSlotId::UI_CHROME,
        ui.selected_slot,
        view,
        motion,
        sink,
    ))
    .into_any_element()
}

/// Compact live terminal preview strip (`docs/design-spec.md` §3.3) showing `term_bg`, `term_fg`,
/// `cursor`/`cursor_text`, `selection_bg`/`selection_fg`, and live ANSI colors while the centered
/// Preferences modal covers the underlying terminal canvas.
fn render_terminal_preview_strip(i18n: &I18nSnapshot, theme: &ResolvedTheme) -> AnyElement {
    let ct = &theme.components;
    let c = &theme.palette.colors;
    let a = &theme.palette.ansi;
    let mono_family = if cfg!(target_os = "macos") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    };

    let terminal_box = div()
        .w_full()
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(ct.radius_md))
        .bg(rgb_to_hsla(c.term_bg, 1.0))
        .border_1()
        .border_color(ct.border_overlay)
        .font_family(mono_family)
        .text_size(px(11.5))
        .line_height(px(17.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(5.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .child(
                    div()
                        .text_color(rgb_to_hsla(a.cyan, 1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("~/pawsh"),
                )
                .child(div().text_color(rgb_to_hsla(a.magenta, 1.0)).child("main"))
                .child(div().text_color(rgb_to_hsla(c.accent, 1.0)).child("$"))
                .child(
                    div()
                        .text_color(rgb_to_hsla(c.term_fg, 1.0))
                        .child("cargo test"),
                )
                .child(
                    div()
                        .px(px(4.0))
                        .rounded(px(ct.radius_xs))
                        .bg(rgb_to_hsla(c.selection_bg, 1.0))
                        .text_color(rgb_to_hsla(c.selection_fg, 1.0))
                        .child(i18n.msg_shared(ThemesKey::ColorsPreviewSelected)),
                )
                .child(
                    div()
                        .px(px(2.5))
                        .rounded(px(2.0))
                        .bg(rgb_to_hsla(c.cursor, 1.0))
                        .text_color(rgb_to_hsla(c.cursor_text, 1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("A"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .items_center()
                .gap(px(10.0))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_size(px(11.0))
                .child(
                    div()
                        .text_color(rgb_to_hsla(a.green, 1.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("ok 48 passed"),
                )
                .child(div().text_color(rgb_to_hsla(a.yellow, 1.0)).child("0 warn"))
                .child(div().text_color(rgb_to_hsla(a.red, 1.0)).child("0 err"))
                .child(div().text_color(rgb_to_hsla(a.blue, 1.0)).child("0.42s")),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(ThemesKey::ColorsPreviewTitle), ct)
                .trailing(theme.palette.name.clone()),
        )
        .child(terminal_box)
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
    let i18n = view.i18n.as_ref();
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
            .monospace(true)
    });

    // Header right: contrast pill + before/after split preview + Revert icon
    let mut header_right = div().flex_shrink_0().flex().items_center().gap(px(6.0));
    if let Some(badge) = contrast_badge {
        header_right = header_right.child(badge);
    }

    let orig_hex = original.to_hex();
    let cur_hex = current.to_hex();
    let orig_tip = i18n.fmt_shared(ThemesKey::tooltip_original_color(orig_hex.as_str()));
    let cur_tip = i18n.fmt_shared(ThemesKey::tooltip_current_color(cur_hex.as_str()));
    let mut orig_half = div()
        .id("color-editor-before-swatch")
        .w(px(18.0))
        .h_full()
        .bg(rgb_to_hsla(original, 1.0))
        .tooltip(TooltipView::for_text(orig_tip, ct, motion));
    if changed {
        let revert_cb = dispatch_msg(
            sink,
            ThemesMessage::SetThemeColor {
                slot,
                color: original,
            },
        );
        orig_half = orig_half
            .cursor_pointer()
            .on_click(move |_, window, cx| revert_cb(window, cx));
    }

    let cur_half = div()
        .id("color-editor-after-swatch")
        .w(px(18.0))
        .h_full()
        .bg(rgb_to_hsla(current, 1.0))
        .tooltip(TooltipView::for_text(cur_tip, ct, motion));

    let before_after = div()
        .flex_shrink_0()
        .h(px(20.0))
        .rounded(px(ct.radius_xs))
        .overflow_hidden()
        .border_1()
        .border_color(ct.border_overlay)
        .flex()
        .child(orig_half)
        .child(cur_half);
    header_right = header_right.child(before_after);

    if changed {
        header_right = header_right.child(
            IconButton::new("color-editor-revert", IconName::RotateCcw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(22.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(ThemesKey::TooltipRevertColor))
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

    // Hex TextInput (full TextEditState selection/drag/clipboard) + RGB/HSL SegmentedControl
    let hex_focused = ui.hex_focused;
    let fallback_state = TextEditState::new(current.to_hex());
    let hex_state = if hex_focused || !ui.hex_input.is_empty() {
        &ui.hex_input
    } else {
        &fallback_state
    };
    let hex_hint = if ui.hex_invalid {
        view.msg(ThemesKey::ColorsInvalidHex)
    } else if hex_focused {
        view.msg(ThemesKey::ColorsEnter)
    } else {
        view.msg(ThemesKey::ColorsHex)
    };
    let hex_hint_tone = if ui.hex_invalid {
        Tone::Danger
    } else if hex_focused {
        Tone::Accent
    } else {
        Tone::Neutral
    };

    let sink_hex_focus = Rc::clone(sink);
    let sink_hex_select = Rc::clone(sink);
    let hex_field = div().flex_1().min_w(px(0.0)).child(
        TextInput::from_state("color-editor-hex-input", hex_state, ct)
            .placeholder(view.msg(ThemesKey::ColorsPlaceholderHex))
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
                    HostAction::plugin_message(PLUGIN_ID, ThemesMessage::SetHexFocus(true)),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                sink_hex_select(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        ThemesMessage::SetHexSelection { anchor, cursor },
                    ),
                    window,
                    cx,
                );
            }),
    );

    let mode_switch = SegmentedControl::new(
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
    .size(ControlSize::Md)
    .compact()
    .motion(motion);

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

    // Curated 16-swatch strip (2 evenly distributed rows of 8 full-width SwatchPills)
    let swatches = curated_swatches(&theme.palette);
    let mut swatch_rows = div().w_full().flex().flex_col().gap(px(5.0));
    for (row_idx, chunk) in swatches.chunks(8).enumerate() {
        let mut srow = CardRow::new().gap(5.0);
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
                .size(ControlSize::Sm)
                .full_width(true)
                .tooltip(sw_color.to_hex())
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
                    .child(view.msg(slot.key())),
            )
            .child(header_right),
    );

    if slot == ColorSlotId::Accent && use_system_accent {
        content = content.child(
            Banner::new(
                "colors-system-accent-hint",
                view.msg(ThemesKey::SystemAccentEditingHint),
                ct,
            )
            .tone(Tone::Accent)
            .icon(IconName::Palette)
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

#[inline]
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "slider value is rounded and clamped to the exact u8 range 0.0..=255.0"
)]
fn slider_unit_to_u8(t: f32) -> u8 {
    (t * 255.0).round().clamp(0.0, 255.0) as u8
}

fn render_rgb_sliders(
    slot: ColorSlotId,
    current: RgbColor,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let sample_r = move |t: f32| RgbColor::new(slider_unit_to_u8(t), current.g, current.b);
    let sample_g = move |t: f32| RgbColor::new(current.r, slider_unit_to_u8(t), current.b);
    let sample_b = move |t: f32| RgbColor::new(current.r, current.g, slider_unit_to_u8(t));

    let r_row = render_channel_row(
        "color-slider-r",
        "color-stepper-r",
        "R",
        format!("{}", current.r),
        f32::from(current.r) / 255.0,
        current,
        current.r > 0,
        current.r < 255,
        RgbColor::new(current.r.saturating_sub(1), current.g, current.b),
        RgbColor::new(current.r.saturating_add(1), current.g, current.b),
        sample_r,
        sample_r,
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
        f32::from(current.g) / 255.0,
        current,
        current.g > 0,
        current.g < 255,
        RgbColor::new(current.r, current.g.saturating_sub(1), current.b),
        RgbColor::new(current.r, current.g.saturating_add(1), current.b),
        sample_g,
        sample_g,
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
        f32::from(current.b) / 255.0,
        current,
        current.b > 0,
        current.b < 255,
        RgbColor::new(current.r, current.g, current.b.saturating_sub(1)),
        RgbColor::new(current.r, current.g, current.b.saturating_add(1)),
        sample_b,
        sample_b,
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
    // Preserve the user's actual S & L when scrubbing Hue (only nudge pure grayscale so a
    // hue drag has a visible tint, without distorting dark backgrounds or soft pastels).
    let hue_pick_s = if hsl.s < 1.0 { 45.0 } else { hsl.s };
    let hue_pick_l = hsl.l.clamp(4.0, 96.0);
    let track_h = move |t: f32| {
        hsl_to_rgb(HslColor::new(
            t * 360.0,
            hsl.s.max(65.0),
            hsl.l.clamp(38.0, 62.0),
        ))
    };
    let pick_h = move |t: f32| hsl_to_rgb(HslColor::new(t * 360.0, hue_pick_s, hue_pick_l));
    let sample_s = move |t: f32| hsl_to_rgb(HslColor::new(hsl.h, t * 100.0, hsl.l));
    let sample_l = move |t: f32| hsl_to_rgb(HslColor::new(hsl.h, hsl.s, t * 100.0));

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
            hue_pick_s,
            hue_pick_l,
        )),
        hsl_to_rgb(HslColor::new(
            (hsl.h + 4.0).rem_euclid(360.0),
            hue_pick_s,
            hue_pick_l,
        )),
        track_h,
        pick_h,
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
        sample_s,
        sample_s,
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
        sample_l,
        sample_l,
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

#[allow(
    clippy::too_many_arguments,
    reason = "internal color-channel row binds slider/stepper IDs, readouts, bounds, sampler callbacks, theme, and action sink"
)]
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
    track_sample_at: impl Fn(f32) -> RgbColor + Copy + 'static,
    pick_sample_at: impl Fn(f32) -> RgbColor + Copy + 'static,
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
                    color: pick_sample_at(t),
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
        |t| rgb_to_hsla(track_sample_at(t), 1.0),
        ct,
        on_pick,
    )
    .motion(motion);

    let stepper = NumericStepper::new(stepper_id, readout, IconName::Minus, IconName::Plus, ct)
        .size(ControlSize::Xs)
        .min_value_width(38.0)
        .can_decrement(can_dec)
        .can_increment(can_inc)
        .tooltips(
            view.msg(ThemesKey::TooltipDecrease),
            view.msg(ThemesKey::TooltipIncrease),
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
                .text_center()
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

/// Renders a clean 2-column token list backed by equal-height [`CardRow`] + [`SelectableCard`]s.
fn render_token_grid(
    heading: impl Into<SharedString>,
    id_prefix: &'static str,
    slots: &[ColorSlotId],
    selected: ColorSlotId,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let mut rows = div().w_full().flex().flex_col().gap(px(5.0));
    for (row_idx, pair) in slots.chunks(2).enumerate() {
        let mut row = CardRow::new().gap(6.0);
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
            row = row.child(div().w_full());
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

    SelectableCard::new((id_prefix, idx), is_selected, ct)
        .padding(7.0)
        .radius(ct.radius_sm)
        .fill_height(true)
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
                .min_w(px(0.0))
                .overflow_hidden()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(18.0))
                        .h(px(18.0))
                        .rounded(px(ct.radius_xs))
                        .flex_shrink_0()
                        .bg(rgb_to_hsla(color, 1.0))
                        .border_1()
                        .border_color(if is_selected {
                            ct.accent
                        } else {
                            swatch_dot_border(color, theme)
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .min_w(px(0.0))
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
                                .whitespace_nowrap()
                                .truncate()
                                .child(i18n.msg_shared(slot.key())),
                        )
                        .child(
                            div()
                                .min_w(px(0.0))
                                .text_size(px(10.0))
                                .text_color(theme.text_muted)
                                .whitespace_nowrap()
                                .truncate()
                                .child(color.to_hex()),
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
    let normal_row = render_ansi_row(
        &ColorSlotId::ANSI_NORMAL,
        selected,
        i18n,
        theme,
        motion,
        sink,
    );
    let bright_row = render_ansi_row(
        &ColorSlotId::ANSI_BRIGHT,
        selected,
        i18n,
        theme,
        motion,
        sink,
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(ThemesKey::ColorsSectionAnsi), ct)
                .trailing(i18n.msg_shared(ThemesKey::ColorsSectionAnsiHint)),
        )
        .child(normal_row)
        .child(bright_row)
        .into_any_element()
}

fn render_ansi_row(
    slots: &[ColorSlotId; 8],
    selected: ColorSlotId,
    i18n: &I18nSnapshot,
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
        let tooltip_label = format!("{} · {}", i18n.msg(slot.key()), color.to_hex());

        let border_col = if is_selected {
            rgb_to_hsla(label_fg, 0.92)
        } else {
            swatch_dot_border(color, theme)
        };

        let radius_sm = ct.radius_sm;
        let bg_col = rgb_to_hsla(color, 1.0);
        let fg_col = rgb_to_hsla(label_fg, 0.92);
        let focus_shadow = is_selected.then(|| ct.focus_halo_shadow(0.95));
        let inner_radius = (ct.radius_sm - 2.0).max(2.0);
        let inner_border = rgb_to_hsla(label_fg, 0.65);
        let comp_copy = *ct;
        let cell = with_hover_motion(
            ("ansi-cell-hover", idx as usize),
            true,
            &motion,
            move |hover_t| {
                let mut el = div()
                    .id(("ansi-cell", idx as usize))
                    .relative()
                    .flex_1()
                    .min_w(px(0.0))
                    .h(px(28.0))
                    .rounded(px(radius_sm))
                    .bg(bg_col)
                    .border_1()
                    .border_color(border_col)
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .text_size(px(10.5))
                    .font_weight(if is_selected {
                        FontWeight::BOLD
                    } else {
                        FontWeight::SEMIBOLD
                    })
                    .text_color(fg_col)
                    .opacity(lerp_f32(1.0, 0.90, hover_t))
                    .cursor_pointer()
                    .active(move |s| {
                        if allow_detent {
                            s.relative().top(px(0.5))
                        } else {
                            s
                        }
                    })
                    .tooltip(TooltipView::for_text(tooltip_label, &comp_copy, motion))
                    .when_some(focus_shadow, Styled::shadow)
                    .on_click(move |_, window, cx| {
                        sink_click(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                ThemesMessage::SelectColorSlot(slot),
                            ),
                            window,
                            cx,
                        );
                    })
                    .child(format!("{idx}"));

                if is_selected {
                    el = el.child(
                        div()
                            .absolute()
                            .inset(px(1.5))
                            .rounded(px(inner_radius))
                            .border_1()
                            .border_color(inner_border),
                    );
                }

                el
            },
        );

        row = row.child(cell);
    }
    row.into_any_element()
}
