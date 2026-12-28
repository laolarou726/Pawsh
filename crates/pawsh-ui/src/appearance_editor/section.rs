//! Collapsible Appearance Overrides section UI for [`super`].

use super::{
    APPEARANCE_FONT_PRESETS, AppearanceDraftField, AppearanceEditorAction,
    AppearanceEditorCallback, AppearanceEditorLabels, AppearanceEditorProps,
    render_appearance_preview_card, resolve_theme_catalog_entries,
};
use crate::icons::{ICON_SM, IconName, render_icon};
use crate::theme_runtime::{rgb_to_hsla, swatch_dot_border};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_components::{
    Button, ButtonVariant, Chip, CollapsibleSection, ControlSize, Divider, FormField,
    NumericStepper, SegmentedControl, SegmentedItem, SegmentedPillStyle, Slider, SliderPickHandler,
    TextInput, VirtualList, ui_rem,
};
use pawsh_core::{AppearanceOverrides, BackgroundImageFit, CursorShape, f32_to_u8_clamped};
use pawsh_plugin_api::ThemeCatalogEntry;
use std::rc::Rc;

/// Renders the full collapsible Appearance Overrides section with Live Preview card,
/// Theme picker, Font family, Font size, Line height, Cursor shape & blink, Opacity,
/// Background image (with Browse… / Clear / Fit / Opacity), and Reset to Inherit button.
pub fn render_appearance_editor_section(
    props: &AppearanceEditorProps<'_>,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let motion = props.motion;
    let draft = props.draft;
    let labels = AppearanceEditorLabels::for_locale(props.locale);
    let override_count = draft.override_count();

    let trailing_badge = if override_count == 0 {
        labels.inherit_global.clone()
    } else {
        SharedString::from(format!("{override_count} {}", labels.override_count_suffix))
    };

    let cb_toggle = Rc::clone(on_action);
    let mut section = CollapsibleSection::new(
        SharedString::from(format!("{}-appearance-section", props.id_prefix)),
        labels.section_title.clone(),
        draft.expanded,
        IconName::ChevronRight,
        ct,
    )
    .trailing(trailing_badge)
    .motion(motion)
    .on_toggle(move |window, cx| {
        cb_toggle(AppearanceEditorAction::ToggleExpanded, window, cx);
    });

    if !draft.expanded {
        return section.into_any_element();
    }

    let mut controls = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(9.0))
        .child(render_appearance_preview_card(props, &labels))
        .child(render_theme_picker_field(props, &labels, on_action))
        .child(render_font_family_field(props, &labels, on_action))
        .child(render_font_metrics_row(props, &labels, on_action))
        .child(render_cursor_row(props, &labels, on_action))
        .child(render_opacity_field(props, &labels, on_action))
        .child(render_background_image_field(props, &labels, on_action));

    if override_count > 0 {
        let cb_reset_all = Rc::clone(on_action);
        controls = controls.child(Divider::horizontal(ct).margin(0.0)).child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    SharedString::from(format!("{}-appearance-reset-all", props.id_prefix)),
                    labels.reset_all.clone(),
                    ct,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(move |window, cx| {
                    cb_reset_all(AppearanceEditorAction::ResetAll, window, cx);
                }),
            ),
        );
    }

    section = section.child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(4.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(ui_rem(5.0))
                    .child(render_icon(IconName::Palette, ICON_SM - 2.0, ct.text_muted))
                    .child(
                        div()
                            .text_size(ui_rem(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(ct.text_muted)
                            .child(labels.live_preview),
                    ),
            )
            .child(controls),
    );

    section.into_any_element()
}

/// Virtualized 2-column theme picker row item used by `uniform_list`.
#[derive(Clone)]
enum ThemePickerCell {
    Inherit { label: SharedString },
    Entry(ThemeCatalogEntry),
}

fn render_theme_picker_field(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let theme = props.global_theme;
    let ct = &theme.components;
    let motion = props.motion;
    let catalog = resolve_theme_catalog_entries(props.services);
    let active_theme_id = props.draft.theme.clone();
    let inherit_theme_label = SharedString::from(format!(
        "{} ({})",
        labels.inherit_global, theme.palette.name
    ));

    let mut cells: Vec<ThemePickerCell> = Vec::with_capacity(catalog.len() + 1);
    cells.push(ThemePickerCell::Inherit {
        label: inherit_theme_label,
    });
    cells.extend(catalog.into_iter().map(ThemePickerCell::Entry));

    // Pack into uniform 2-column rows for smooth O(visible) `VirtualList` virtualization
    // even when 50–200+ built-in & custom themes are installed.
    let row_count = cells.len().div_ceil(2);
    let cells_rc = Rc::new(cells);
    let theme_rc = Rc::new(theme.clone());
    let id_prefix = props.id_prefix;
    let on_action_rc = Rc::clone(on_action);

    let list_el = VirtualList::uniform(
        SharedString::from(format!("{id_prefix}-appearance-theme-list")),
        row_count,
        ui_rem(33.0),
        move |range, _window, _cx| {
            let mut rows = Vec::with_capacity(range.len());
            let ct = &theme_rc.components;
            for row_idx in range {
                let left_idx = row_idx * 2;
                let right_idx = left_idx + 1;
                let mut row_div = div()
                    .w_full()
                    .h(ui_rem(33.0))
                    .pb(ui_rem(5.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(5.0));

                for slot_idx in [left_idx, right_idx] {
                    if let Some(cell) = cells_rc.get(slot_idx) {
                        let cell_el: AnyElement = match cell {
                            ThemePickerCell::Inherit { label } => {
                                let cb = Rc::clone(&on_action_rc);
                                let selected = active_theme_id.is_none();
                                div()
                                    .id(SharedString::from(format!(
                                        "{id_prefix}-appearance-theme-inherit"
                                    )))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h_full()
                                    .px(ui_rem(7.0))
                                    .rounded(ui_rem(ct.radius_sm))
                                    .border_1()
                                    .border_color(if selected {
                                        ct.accent
                                    } else {
                                        ct.border_subtle
                                    })
                                    .bg(if selected {
                                        ct.accent_subtle
                                    } else {
                                        ct.control_bg
                                    })
                                    .cursor_pointer()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(ui_rem(5.0))
                                    .on_click(move |_, window, cx| {
                                        cb(AppearanceEditorAction::SetTheme(None), window, cx);
                                    })
                                    .child(render_icon(
                                        IconName::Palette,
                                        11.0,
                                        if selected { ct.accent } else { ct.text_muted },
                                    ))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_size(ui_rem(10.5))
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if selected {
                                                ct.text
                                            } else {
                                                ct.text_muted
                                            })
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(label.clone()),
                                    )
                                    .into_any_element()
                            }
                            ThemePickerCell::Entry(entry) => {
                                let is_selected = active_theme_id.as_deref().is_some_and(|sel| {
                                    sel.eq_ignore_ascii_case(&entry.id)
                                        || sel.eq_ignore_ascii_case(&entry.name)
                                });
                                let entry_id = entry.id.clone();
                                let cb_theme = Rc::clone(&on_action_rc);
                                let bg_dot = rgb_to_hsla(entry.bg, 1.0);
                                let accent_dot = rgb_to_hsla(entry.accent, 1.0);
                                let dot_border = swatch_dot_border(entry.bg, &theme_rc);

                                div()
                                    .id(SharedString::from(format!(
                                        "{id_prefix}-appearance-theme-{}",
                                        entry.id
                                    )))
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .h_full()
                                    .px(ui_rem(7.0))
                                    .rounded(ui_rem(ct.radius_sm))
                                    .border_1()
                                    .border_color(if is_selected {
                                        ct.accent
                                    } else {
                                        ct.border_subtle
                                    })
                                    .bg(if is_selected {
                                        ct.accent_subtle
                                    } else {
                                        ct.control_bg
                                    })
                                    .cursor_pointer()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(ui_rem(5.0))
                                    .on_click(move |_, window, cx| {
                                        cb_theme(
                                            AppearanceEditorAction::SetTheme(Some(
                                                entry_id.clone(),
                                            )),
                                            window,
                                            cx,
                                        );
                                    })
                                    .child(
                                        div()
                                            .w(ui_rem(10.0))
                                            .h(ui_rem(10.0))
                                            .flex_shrink_0()
                                            .rounded(ui_rem(3.0))
                                            .bg(bg_dot)
                                            .border_1()
                                            .border_color(dot_border)
                                            .flex()
                                            .items_end()
                                            .justify_end()
                                            .child(
                                                div()
                                                    .w(ui_rem(4.0))
                                                    .h(ui_rem(4.0))
                                                    .rounded_full()
                                                    .bg(accent_dot),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w(px(0.0))
                                            .text_size(ui_rem(10.5))
                                            .font_weight(if is_selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_selected {
                                                ct.text
                                            } else {
                                                ct.text_muted
                                            })
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .into_any_element()
                            }
                        };
                        row_div = row_div.child(cell_el);
                    } else {
                        row_div = row_div.child(div().flex_1().min_w(px(0.0)));
                    }
                }
                rows.push(row_div);
            }
            rows
        },
    )
    .sizing_behavior(ListSizingBehavior::Infer)
    .motion(motion)
    .w_full()
    .max_h(ui_rem(148.0));

    FormField::new(labels.theme_label.clone(), ct)
        .child(list_el)
        .into_any_element()
}

fn render_font_family_field(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let motion = props.motion;
    let draft = props.draft;
    let font_focused = props.focused_field == Some(AppearanceDraftField::FontFamily);
    let cb_font_focus = Rc::clone(on_action);
    let cb_font_sel = Rc::clone(on_action);
    let cb_font_clear = Rc::clone(on_action);
    let font_placeholder = SharedString::from(format!(
        "{} ({})",
        labels.inherit_global, props.global_terminal.font_family
    ));

    let mut font_input = TextInput::new(
        SharedString::from(format!("{}-appearance-font-input", props.id_prefix)),
        draft.font_family.text().to_string(),
        ct,
    )
    .state(&draft.font_family)
    .placeholder(font_placeholder)
    .focused(font_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        cb_font_focus(
            AppearanceEditorAction::FocusField(AppearanceDraftField::FontFamily),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        cb_font_sel(
            AppearanceEditorAction::SetFieldSelection {
                field: AppearanceDraftField::FontFamily,
                anchor,
                cursor,
            },
            window,
            cx,
        );
    });
    if !draft.font_family.is_empty() {
        font_input = font_input
            .clear_icon(IconName::Close)
            .clear_tooltip(labels.clear.clone())
            .on_clear(move |window, cx| {
                cb_font_clear(AppearanceEditorAction::ClearFontFamily, window, cx);
            });
    }

    let cb_font_inherit = Rc::clone(on_action);
    let mut font_presets_row = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(4.0))
        .child(
            Chip::new(
                SharedString::from(format!("{}-appearance-font-inherit", props.id_prefix)),
                labels.inherit_global.clone(),
                ct,
            )
            .size(ControlSize::Xs)
            .active(draft.font_family.text().trim().is_empty())
            .bordered(true)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_font_inherit(
                    AppearanceEditorAction::SetFontFamilyPreset(None),
                    window,
                    cx,
                );
            }),
        );

    for (idx, preset) in APPEARANCE_FONT_PRESETS.iter().enumerate() {
        let active = draft.font_family.text().trim().eq_ignore_ascii_case(preset);
        let cb_preset = Rc::clone(on_action);
        let fam = (*preset).to_string();
        font_presets_row = font_presets_row.child(
            Chip::new(
                SharedString::from(format!("{}-appearance-font-preset-{idx}", props.id_prefix)),
                *preset,
                ct,
            )
            .size(ControlSize::Xs)
            .active(active)
            .bordered(true)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_preset(
                    AppearanceEditorAction::SetFontFamilyPreset(Some(fam.clone())),
                    window,
                    cx,
                );
            }),
        );
    }

    FormField::new(labels.font_family_label.clone(), ct)
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(ui_rem(5.0))
                .child(font_input)
                .child(font_presets_row),
        )
        .into_any_element()
}

fn render_font_metrics_row(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let motion = props.motion;
    let draft = props.draft;

    let eff_font_size = draft
        .font_size_tenths
        .map_or(props.global_terminal.font_size, |v| f32::from(v) / 10.0);
    let font_size_label = if draft.font_size_tenths.is_some() {
        format!("{eff_font_size:.1} pt")
    } else {
        format!("{} ({eff_font_size:.1})", labels.reset)
    };
    let cb_fs_dec = Rc::clone(on_action);
    let cb_fs_inc = Rc::clone(on_action);
    let cb_fs_reset = Rc::clone(on_action);

    let mut fs_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .child(
            NumericStepper::new(
                SharedString::from(format!("{}-appearance-font-size", props.id_prefix)),
                font_size_label,
                IconName::Minus,
                IconName::Plus,
                ct,
            )
            .size(ControlSize::Xs)
            .min_value_width(72.0)
            .can_decrement(eff_font_size > AppearanceOverrides::MIN_FONT_SIZE + 0.05)
            .can_increment(eff_font_size < AppearanceOverrides::MAX_FONT_SIZE - 0.05)
            .motion(motion)
            .on_decrement(move |window, cx| {
                cb_fs_dec(AppearanceEditorAction::StepFontSize(-0.5), window, cx);
            })
            .on_increment(move |window, cx| {
                cb_fs_inc(AppearanceEditorAction::StepFontSize(0.5), window, cx);
            }),
        );
    if draft.font_size_tenths.is_some() {
        fs_row = fs_row.child(
            Button::new(
                SharedString::from(format!("{}-appearance-font-size-reset", props.id_prefix)),
                labels.reset.clone(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_fs_reset(AppearanceEditorAction::ResetFontSize, window, cx);
            }),
        );
    }

    let eff_line_height = draft
        .line_height_hundredths
        .map_or(props.global_terminal.line_height, |v| f32::from(v) / 100.0);
    let line_height_label = if draft.line_height_hundredths.is_some() {
        format!("{eff_line_height:.2}")
    } else {
        format!("{} ({eff_line_height:.2})", labels.reset)
    };
    let cb_lh_dec = Rc::clone(on_action);
    let cb_lh_inc = Rc::clone(on_action);
    let cb_lh_reset = Rc::clone(on_action);

    let mut lh_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .child(
            NumericStepper::new(
                SharedString::from(format!("{}-appearance-line-height", props.id_prefix)),
                line_height_label,
                IconName::Minus,
                IconName::Plus,
                ct,
            )
            .size(ControlSize::Xs)
            .min_value_width(72.0)
            .can_decrement(eff_line_height > AppearanceOverrides::MIN_LINE_HEIGHT + 0.01)
            .can_increment(eff_line_height < AppearanceOverrides::MAX_LINE_HEIGHT - 0.01)
            .motion(motion)
            .on_decrement(move |window, cx| {
                cb_lh_dec(AppearanceEditorAction::StepLineHeight(-0.05), window, cx);
            })
            .on_increment(move |window, cx| {
                cb_lh_inc(AppearanceEditorAction::StepLineHeight(0.05), window, cx);
            }),
        );
    if draft.line_height_hundredths.is_some() {
        lh_row = lh_row.child(
            Button::new(
                SharedString::from(format!("{}-appearance-line-height-reset", props.id_prefix)),
                labels.reset.clone(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_lh_reset(AppearanceEditorAction::ResetLineHeight, window, cx);
            }),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(10.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(160.0))
                .child(FormField::new(labels.font_size_label.clone(), ct).child(fs_row)),
        )
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(160.0))
                .child(FormField::new(labels.line_height_label.clone(), ct).child(lh_row)),
        )
        .into_any_element()
}

fn render_cursor_row(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let motion = props.motion;
    let draft = props.draft;

    let cursor_shape_idx = match draft.cursor_shape {
        None | Some(CursorShape::Hidden) => 0,
        Some(CursorShape::Block | CursorShape::HollowBlock) => 1,
        Some(CursorShape::Beam) => 2,
        Some(CursorShape::Underline) => 3,
    };
    let cb_cursor_shape = Rc::clone(on_action);
    let cursor_shape_seg = SegmentedControl::new(
        SharedString::from(format!("{}-appearance-cursor-shape", props.id_prefix)),
        vec![
            SegmentedItem::new(labels.reset.clone()),
            SegmentedItem::new(labels.cursor_block.clone()),
            SegmentedItem::new(labels.cursor_bar.clone()),
            SegmentedItem::new(labels.cursor_underline.clone()),
        ],
        cursor_shape_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let shape = match idx {
            1 => Some(CursorShape::Block),
            2 => Some(CursorShape::Beam),
            3 => Some(CursorShape::Underline),
            _ => None,
        };
        cb_cursor_shape(AppearanceEditorAction::SetCursorShape(shape), window, cx);
    });

    let cursor_blink_idx = match draft.cursor_blink {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    let cb_cursor_blink = Rc::clone(on_action);
    let cursor_blink_seg = SegmentedControl::new(
        SharedString::from(format!("{}-appearance-cursor-blink", props.id_prefix)),
        vec![
            SegmentedItem::new(labels.reset.clone()),
            SegmentedItem::new(labels.blink_on.clone()),
            SegmentedItem::new(labels.blink_off.clone()),
        ],
        cursor_blink_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .pill_style(SegmentedPillStyle::Elevated)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        let blink = match idx {
            1 => Some(true),
            2 => Some(false),
            _ => None,
        };
        cb_cursor_blink(AppearanceEditorAction::SetCursorBlink(blink), window, cx);
    });

    div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(10.0))
        .child(
            div().flex_1().min_w(ui_rem(180.0)).child(
                FormField::new(labels.cursor_shape_label.clone(), ct).child(cursor_shape_seg),
            ),
        )
        .child(
            div().flex_1().min_w(ui_rem(140.0)).child(
                FormField::new(labels.cursor_blink_label.clone(), ct).child(cursor_blink_seg),
            ),
        )
        .into_any_element()
}

fn render_opacity_field(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let theme = props.global_theme;
    let ct = &theme.components;
    let motion = props.motion;
    let draft = props.draft;
    let hc_active = theme.palette.high_contrast;
    let eff_opacity_pct = draft
        .opacity_pct
        .unwrap_or_else(|| f32_to_u8_clamped((theme.eff_window_opacity * 100.0).round()).min(100));
    let opacity_norm = f32::from(eff_opacity_pct) / 100.0;
    let cb_opacity_slider = Rc::clone(on_action);
    let on_opacity_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
        let pct = f32_to_u8_clamped((t.clamp(0.0, 1.0) * 100.0).round()).min(100);
        cb_opacity_slider(AppearanceEditorAction::SetOpacityPct(Some(pct)), window, cx);
    });
    let opacity_trailing = if hc_active {
        "100%".to_string()
    } else if let Some(pct) = draft.opacity_pct {
        format!("{pct}%")
    } else {
        format!("{} ({eff_opacity_pct}%)", labels.reset)
    };

    let cb_op_reset = Rc::clone(on_action);
    let mut opacity_presets = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(4.0))
        .child(
            Chip::new(
                SharedString::from(format!("{}-appearance-opacity-inherit", props.id_prefix)),
                labels.inherit_global.clone(),
                ct,
            )
            .size(ControlSize::Xs)
            .active(draft.opacity_pct.is_none())
            .disabled(hc_active)
            .bordered(true)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_op_reset(AppearanceEditorAction::SetOpacityPct(None), window, cx);
            }),
        );
    for pct in [70u8, 85, 92, 100] {
        let cb_p = Rc::clone(on_action);
        opacity_presets = opacity_presets.child(
            Chip::new(
                SharedString::from(format!("{}-appearance-opacity-{pct}", props.id_prefix)),
                format!("{pct}%"),
                ct,
            )
            .size(ControlSize::Xs)
            .active(draft.opacity_pct == Some(pct))
            .disabled(hc_active)
            .bordered(true)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_p(AppearanceEditorAction::SetOpacityPct(Some(pct)), window, cx);
            }),
        );
    }

    let mut opacity_field = FormField::new(
        SharedString::from(format!("{} · {opacity_trailing}", labels.opacity_label)),
        ct,
    )
    .child(
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(ui_rem(5.0))
            .child(
                Slider::new(
                    SharedString::from(format!("{}-appearance-opacity-slider", props.id_prefix)),
                    if hc_active { 1.0 } else { opacity_norm },
                    ct,
                    on_opacity_pick,
                )
                .disabled(hc_active)
                .motion(motion),
            )
            .child(opacity_presets),
    );
    if hc_active {
        opacity_field = opacity_field.description(labels.opacity_hc_note.clone());
    }

    opacity_field.into_any_element()
}

fn render_background_image_field(
    props: &AppearanceEditorProps<'_>,
    labels: &AppearanceEditorLabels,
    on_action: &AppearanceEditorCallback,
) -> AnyElement {
    let ct = &props.global_theme.components;
    let motion = props.motion;
    let draft = props.draft;
    let bg_focused = props.focused_field == Some(AppearanceDraftField::BackgroundImage);
    let cb_bg_focus = Rc::clone(on_action);
    let cb_bg_sel = Rc::clone(on_action);
    let cb_bg_clear = Rc::clone(on_action);
    let cb_bg_browse = Rc::clone(on_action);
    let has_bg_path = !draft.background_image.text().trim().is_empty();

    let mut bg_input = TextInput::new(
        SharedString::from(format!("{}-appearance-bg-image-input", props.id_prefix)),
        draft.background_image.text().to_string(),
        ct,
    )
    .state(&draft.background_image)
    .placeholder(labels.background_image_placeholder.clone())
    .focused(bg_focused)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_focus(move |window, cx| {
        cb_bg_focus(
            AppearanceEditorAction::FocusField(AppearanceDraftField::BackgroundImage),
            window,
            cx,
        );
    })
    .on_selection_change(move |anchor, cursor, window, cx| {
        cb_bg_sel(
            AppearanceEditorAction::SetFieldSelection {
                field: AppearanceDraftField::BackgroundImage,
                anchor,
                cursor,
            },
            window,
            cx,
        );
    });
    if has_bg_path {
        bg_input = bg_input
            .clear_icon(IconName::Close)
            .clear_tooltip(labels.clear.clone())
            .on_clear(move |window, cx| {
                cb_bg_clear(AppearanceEditorAction::ClearBackgroundImage, window, cx);
            });
    }

    let bg_input_row = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(ui_rem(6.0))
        .child(div().flex_1().min_w(px(0.0)).child(bg_input))
        .child(
            Button::new(
                SharedString::from(format!("{}-appearance-bg-browse", props.id_prefix)),
                labels.browse.clone(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .size(ControlSize::Sm)
            .icon(IconName::FolderOpen)
            .motion(motion)
            .on_click(move |window, cx| {
                cb_bg_browse(AppearanceEditorAction::BrowseBackgroundImage, window, cx);
            }),
        );

    let mut bg_col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(bg_input_row);

    if has_bg_path {
        let fit_idx = draft.background_image_fit.unwrap_or_default().to_index();
        let cb_fit = Rc::clone(on_action);
        let fit_seg = SegmentedControl::new(
            SharedString::from(format!("{}-appearance-bg-fit", props.id_prefix)),
            vec![
                SegmentedItem::new(labels.fit_cover.clone()),
                SegmentedItem::new(labels.fit_contain.clone()),
                SegmentedItem::new(labels.fit_fill.clone()),
                SegmentedItem::new(labels.fit_tile.clone()),
                SegmentedItem::new(labels.fit_center.clone()),
            ],
            fit_idx,
            ct,
        )
        .size(ControlSize::Xs)
        .pill_style(SegmentedPillStyle::Elevated)
        .motion(motion)
        .on_change(move |idx, window, cx| {
            cb_fit(
                AppearanceEditorAction::SetBackgroundImageFit(Some(
                    BackgroundImageFit::from_index(idx),
                )),
                window,
                cx,
            );
        });

        let img_op_pct = draft.background_image_opacity_pct.unwrap_or(35);
        let cb_img_op = Rc::clone(on_action);
        let on_img_op_pick: SliderPickHandler = Rc::new(move |t, window, cx| {
            let pct = f32_to_u8_clamped((t.clamp(0.0, 1.0) * 100.0).round()).min(100);
            cb_img_op(
                AppearanceEditorAction::SetBackgroundImageOpacityPct(Some(pct)),
                window,
                cx,
            );
        });

        bg_col = bg_col
            .child(FormField::new(labels.background_fit_label.clone(), ct).child(fit_seg))
            .child(
                FormField::new(
                    SharedString::from(format!(
                        "{} · {img_op_pct}%",
                        labels.background_opacity_label
                    )),
                    ct,
                )
                .child(
                    Slider::new(
                        SharedString::from(format!(
                            "{}-appearance-bg-opacity-slider",
                            props.id_prefix
                        )),
                        f32::from(img_op_pct) / 100.0,
                        ct,
                        on_img_op_pick,
                    )
                    .motion(motion),
                ),
            );
    }

    FormField::new(labels.background_image_label.clone(), ct)
        .child(bg_col)
        .into_any_element()
}
