use crate::i18n::AppSettingsKey;
use crate::terminal_pane::font_plan::{
    build_effective_font_plan, build_font_features, font_from_plan_with_features,
    parse_font_features_list,
};
use gpui_kit::{
    AnyElement, Font, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, Chip, ControlSize, IconButton, NumericStepper, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_config::TerminalSettings;
use pawsh_core::{CoreKey, CursorBlinkStyle, CursorShape, I18nSnapshot};
use pawsh_motion::{MotionPolicy, lerp_hsla, with_hover_motion};
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::{ICON_SM, IconName};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::ui_rem;

use super::{
    CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState, TerminalAdvancedAction,
    dispatch_advanced_action,
};

/// Curated OpenType programming-font feature tags displayed as quick-toggle chips.
const OPENTYPE_FEATURE_CHIPS: &[(&str, AppSettingsKey)] = &[
    ("calt", AppSettingsKey::FontFeatureCalt),
    ("liga", AppSettingsKey::FontFeatureLiga),
    ("ss01", AppSettingsKey::FontFeatureSs01),
    ("ss02", AppSettingsKey::FontFeatureSs02),
    ("zero", AppSettingsKey::FontFeatureZero),
    ("cv01", AppSettingsKey::FontFeatureCv01),
    ("dlig", AppSettingsKey::FontFeatureDlig),
];

pub(super) fn render_font_ligatures_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let next_ligatures = !terminal.font_ligatures;

    let mut feature_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, &(tag, label_key)) in OPENTYPE_FEATURE_CHIPS.iter().enumerate() {
        let active = terminal.font_features.iter().any(|f| f == tag);
        let current_features = terminal.font_features.clone();
        feature_chips = feature_chips.child(
            Chip::new(("ot-feature-chip", idx), tag, comp)
                .size(ControlSize::Sm)
                .active(active)
                .disabled(!terminal.font_ligatures)
                .tooltip(i18n.msg_shared(label_key))
                .motion(*motion)
                .on_click(move |window, cx| {
                    let mut next = current_features.clone();
                    if let Some(pos) = next.iter().position(|f| f == tag) {
                        next.remove(pos);
                    } else {
                        next.push(tag.to_string());
                    }
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetFontFeatures(next),
                        window,
                        cx,
                    );
                }),
        );
    }

    let display_features = if ui.font_features_focused || !ui.font_features_input.is_empty() {
        ui.font_features_input.clone()
    } else {
        let mut seeded = TextEditState::default();
        seeded.set_text(terminal.font_features.join(", "));
        seeded
    };
    let pending_csv = display_features.text().to_string();

    let features_input = TextInput::from_state("font-features-input", &display_features, comp)
        .placeholder("calt, liga, ss01")
        .focused(ui.font_features_focused)
        .disabled(!terminal.font_ligatures)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeaturesInputFocus(true),
                window,
                cx,
            );
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeaturesInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            dispatch_advanced_action(TerminalAdvancedAction::ClearFontFeaturesInput, window, cx);
            dispatch_advanced_action(
                TerminalAdvancedAction::SetFontFeatures(Vec::new()),
                window,
                cx,
            );
        });

    let apply_features_btn = Button::new(
        "apply-font-features-btn",
        i18n.msg_shared(AppSettingsKey::ActionApply),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .disabled(!terminal.font_ligatures)
    .motion(*motion)
    .on_click(move |window, cx| {
        let parsed = parse_font_features_list(&pending_csv);
        dispatch_advanced_action(TerminalAdvancedAction::SetFontFeatures(parsed), window, cx);
    });

    let features_control = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_stretch()
                .gap(ui_rem(6.0))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(features_input))
                .child(div().flex_shrink_0().child(apply_features_btn)),
        )
        .child(feature_chips);

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            ToggleRow::new(
                "toggle-font-ligatures",
                i18n.msg_shared(AppSettingsKey::FontLigatures),
                terminal.font_ligatures,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetFontLigatures(next_ligatures),
                    window,
                    cx,
                );
            }),
        )
        .child(
            div()
                .w_full()
                .border_t_1()
                .border_color(theme.divider_hairline)
                .child(
                    SettingRow::new(
                        "font-features-row",
                        i18n.msg_shared(AppSettingsKey::FontOpenTypeFeatures),
                        comp,
                    )
                    .indent(true)
                    .disabled(!terminal.font_ligatures)
                    .stacked(true)
                    .control(features_control)
                    .motion(*motion),
                ),
        )
        .into_any_element()
}

pub(super) fn render_font_fallback_section(
    ui: &CoreTerminalUiState,
    chain: &[String],
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_reset = on_action.clone();
    let is_default_chain = chain == TerminalSettings::default().font_chain().as_slice();
    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::FontSection), comp)
        .icon(IconName::Type)
        .trailing_element(
            Button::new(
                "font-chain-reset",
                i18n.msg_shared(CoreKey::ActionReset),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RotateCcw)
            .disabled(is_default_chain)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_reset(CoreTerminalAction::ResetFontChain, window, cx);
            }),
        );

    let chain_len = chain.len();
    let mut chain_list = div()
        .w_full()
        .rounded(ui_rem(comp.radius_md))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    for (idx, family) in chain.iter().enumerate() {
        let is_primary = idx == 0;
        let can_up = idx > 0;
        let can_down = idx + 1 < chain_len;
        let can_remove = chain_len > 1;
        let role_label = i18n.msg_shared(classify_font_role_key(family, is_primary));

        let cb_up = on_action.clone();
        let cb_down = on_action.clone();
        let cb_remove = on_action.clone();

        let font_row_hover_bg = theme.control_hover_bg;
        let divider_hairline = theme.divider_hairline;
        let row_bg_primary = theme.accent_subtle_bg;
        let row_bg_pill = theme.pill_bg;
        let row_accent = theme.accent;
        let row_text = theme.text;
        let row_muted = theme.text_muted;
        let family_label = family.clone();
        let comp_copy = *comp;
        let motion_copy = *motion;
        let move_up_tip = i18n.msg_shared(AppSettingsKey::TooltipFontMoveUp);
        let move_down_tip = i18n.msg_shared(AppSettingsKey::TooltipFontMoveDown);
        let remove_tip = i18n.msg_shared(AppSettingsKey::TooltipFontRemove);

        let row = with_hover_motion(
            ("font-chain-row-hover", idx),
            true,
            motion,
            move |hover_t| {
                let mut row = div()
                    .id(("font-chain-row", idx))
                    .w_full()
                    .px(ui_rem(8.0))
                    .py(ui_rem(6.0))
                    .bg(lerp_hsla(
                        gpui_kit::transparent_black(),
                        font_row_hover_bg,
                        hover_t,
                    ))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(ui_rem(0.0))
                            .flex()
                            .items_center()
                            .gap(ui_rem(8.0))
                            .child(
                                div()
                                    .w(ui_rem(18.0))
                                    .h(ui_rem(18.0))
                                    .rounded(ui_rem(5.0))
                                    .flex_shrink_0()
                                    .bg(if is_primary {
                                        row_bg_primary
                                    } else {
                                        row_bg_pill
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(ui_rem(10.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if is_primary { row_accent } else { row_muted })
                                    .child(format!("{}", idx + 1)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(ui_rem(0.0))
                                    .overflow_hidden()
                                    .flex()
                                    .items_center()
                                    .gap(ui_rem(6.0))
                                    .child(
                                        div()
                                            .min_w(ui_rem(0.0))
                                            .text_size(ui_rem(12.0))
                                            .font_weight(if is_primary {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(row_text)
                                            .whitespace_nowrap()
                                            .truncate()
                                            .child(family_label),
                                    )
                                    .child(div().flex_shrink_0().child(
                                        Badge::new(role_label, &comp_copy).tone(if is_primary {
                                            Tone::Accent
                                        } else {
                                            Tone::Neutral
                                        }),
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(ui_rem(2.0))
                            .flex_shrink_0()
                            .child(
                                IconButton::new(
                                    ("font-move-up", idx),
                                    IconName::ArrowUp,
                                    &comp_copy,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(ICON_SM)
                                .disabled(!can_up)
                                .tooltip(move_up_tip)
                                .motion(motion_copy)
                                .on_click(move |window, cx| {
                                    cb_up(
                                        CoreTerminalAction::MoveFont {
                                            from: idx,
                                            to: idx.saturating_sub(1),
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                IconButton::new(
                                    ("font-move-down", idx),
                                    IconName::ArrowDown,
                                    &comp_copy,
                                )
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(ICON_SM)
                                .disabled(!can_down)
                                .tooltip(move_down_tip)
                                .motion(motion_copy)
                                .on_click(move |window, cx| {
                                    cb_down(
                                        CoreTerminalAction::MoveFont {
                                            from: idx,
                                            to: idx + 1,
                                        },
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .child(
                                IconButton::new(("font-remove", idx), IconName::Close, &comp_copy)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(ICON_SM)
                                    .disabled(!can_remove)
                                    .tooltip(remove_tip)
                                    .motion(motion_copy)
                                    .on_click(move |window, cx| {
                                        cb_remove(
                                            CoreTerminalAction::RemoveFontAt(idx),
                                            window,
                                            cx,
                                        );
                                    }),
                            ),
                    );

                if idx > 0 {
                    row = row.border_t_1().border_color(divider_hairline);
                }
                row
            },
        );
        chain_list = chain_list.child(row);
    }

    let font_focused = ui.font_input_focused;
    let pending_family = ui.font_input.text().trim().to_string();
    let is_empty_input = pending_family.is_empty();
    let cb_focus = on_action.clone();
    let cb_select = on_action.clone();
    let cb_clear = on_action.clone();
    let cb_add = on_action.clone();

    let add_btn = Button::new(
        "add-custom-font-btn",
        i18n.msg_shared(AppSettingsKey::FontAdd),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .icon(IconName::Plus)
    .disabled(is_empty_input)
    .motion(*motion)
    .on_click(move |window, cx| {
        if !pending_family.is_empty() {
            cb_add(
                CoreTerminalAction::AddFontFallback(pending_family.clone()),
                window,
                cx,
            );
        }
    });

    let font_input_field = TextInput::from_state("custom-font-input", &ui.font_input, comp)
        .placeholder(i18n.msg_shared(AppSettingsKey::FontInputPlaceholder))
        .focused(font_focused)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            cb_focus(CoreTerminalAction::SetFontInputFocus(true), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            cb_select(
                CoreTerminalAction::SetFontInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            cb_clear(CoreTerminalAction::ClearFontInput, window, cx);
        });

    let add_row = div()
        .w_full()
        .flex()
        .items_stretch()
        .gap(ui_rem(6.0))
        .child(div().flex_1().min_w(ui_rem(0.0)).child(font_input_field))
        .child(div().flex_shrink_0().child(add_btn));

    let preset_groups = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(render_preset_group(
            0,
            i18n.msg_shared(AppSettingsKey::FontGroupIcon),
            TerminalSettings::ICON_FONT_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ))
        .child(render_preset_group(
            1,
            i18n.msg_shared(AppSettingsKey::FontGroupMono),
            TerminalSettings::ENGLISH_MONO_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ))
        .child(render_preset_group(
            2,
            i18n.msg_shared(AppSettingsKey::FontGroupCjk),
            TerminalSettings::CJK_FONT_PRESETS,
            chain,
            theme,
            motion,
            on_action,
        ));

    let specimen = render_multi_script_specimen(chain, terminal, i18n, theme);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(header)
        .child(chain_list)
        .child(add_row)
        .child(preset_groups)
        .child(specimen)
        .into_any_element()
}

fn render_preset_group(
    group_idx: usize,
    title: SharedString,
    presets: &[&'static str],
    active_chain: &[String],
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mut chips = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, &preset) in presets.iter().enumerate() {
        let already_added = active_chain.iter().any(|f| f.eq_ignore_ascii_case(preset));
        let cb = on_action.clone();
        let family_owned = preset.to_string();
        let chip_key = (group_idx << 8) | idx;

        let mut chip = Chip::new(("font-preset", chip_key), preset, comp)
            .size(ControlSize::Sm)
            .icon(if already_added {
                IconName::Check
            } else {
                IconName::Plus
            })
            .active(already_added)
            .motion(*motion);

        if !already_added {
            chip = chip.on_click(move |window, cx| {
                cb(
                    CoreTerminalAction::AddFontFallback(family_owned.clone()),
                    window,
                    cx,
                );
            });
        }
        chips = chips.child(chip);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(
            div()
                .text_size(ui_rem(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_muted)
                .child(title),
        )
        .child(chips)
        .into_any_element()
}

fn render_multi_script_specimen(
    chain: &[String],
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
) -> AnyElement {
    let preview_font =
        specimen_font_for_chain(chain, terminal.font_ligatures, &terminal.font_features);
    let preview_px = terminal.font_size.clamp(11.5, 15.5);
    let c = &theme.palette.colors;
    let ansi = &theme.palette.ansi;

    let cascade_summary = chain
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(" → ");
    let cascade_label = if chain.len() > 3 {
        format!("{cascade_summary} +{}", chain.len() - 3)
    } else {
        cascade_summary
    };

    div()
        .w_full()
        .p(ui_rem(10.0))
        .rounded(ui_rem(theme.components.radius_md))
        .overflow_hidden()
        .bg(rgb_to_hsla(c.term_bg, 0.92))
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col()
        .gap(ui_rem(5.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(ui_rem(10.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb_to_hsla(c.term_fg, 0.62))
                        .child(i18n.msg_shared(AppSettingsKey::FontSpecimenTitle)),
                )
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(10.0))
                        .text_color(rgb_to_hsla(c.term_fg, 0.52))
                        .whitespace_nowrap()
                        .truncate()
                        .child(cascade_label),
                ),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .font(preview_font.clone())
                .text_size(ui_rem(preview_px))
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.magenta, 1.0))
                        .child("fn"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(c.accent, 1.0))
                        .child("main()"),
                )
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .text_color(rgb_to_hsla(c.term_fg, 1.0))
                        .child("· 0O1lI -> !== >= :: Ok(())"),
                ),
        )
        .child(
            div()
                .w_full()
                .overflow_hidden()
                .font(preview_font)
                .text_size(ui_rem(preview_px))
                .flex()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.green, 1.0))
                        .child("中文终端"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb_to_hsla(c.term_fg, 0.55))
                        .child("·"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(rgb_to_hsla(ansi.cyan, 1.0))
                        .child("日本語"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgb_to_hsla(c.term_fg, 0.55))
                        .child("·"),
                )
                .child(
                    div()
                        .min_w(ui_rem(0.0))
                        .whitespace_nowrap()
                        .truncate()
                        .text_color(rgb_to_hsla(ansi.yellow, 1.0))
                        .child("⌘ ⌥ ⇧"),
                ),
        )
        .into_any_element()
}

fn specimen_font_for_chain(
    chain: &[String],
    ligatures_enabled: bool,
    font_features: &[String],
) -> Font {
    let plan = build_effective_font_plan(
        chain,
        &["Menlo", "Consolas", "PingFang SC", "Monospace"],
        |name| Some(name.to_string()),
        |name| !is_icon_only_font(name),
    );
    let features = build_font_features(ligatures_enabled, font_features);
    font_from_plan_with_features(&plan, false, false, features)
}

fn is_icon_only_font(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.contains("symbols nerd font") || lower.contains("nerd font symbols")
}

fn classify_font_role_key(family: &str, is_primary: bool) -> AppSettingsKey {
    if is_primary {
        return AppSettingsKey::FontRolePrimary;
    }
    if TerminalSettings::ICON_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("nerd")
        || family.to_ascii_lowercase().contains("symbol")
    {
        return AppSettingsKey::FontRoleIcon;
    }
    if TerminalSettings::CJK_FONT_PRESETS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(family))
        || family.to_ascii_lowercase().contains("cjk")
        || family.to_ascii_lowercase().contains("pingfang")
        || family.to_ascii_lowercase().contains("yahei")
    {
        return AppSettingsKey::FontRoleCjk;
    }
    if family.to_ascii_lowercase().contains("emoji") {
        return AppSettingsKey::FontRoleEmoji;
    }
    AppSettingsKey::FontRoleFallback
}

pub(super) fn render_font_size_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [f32; 5] = [11.0, 12.5, 13.5, 15.0, 18.0];
    let mut chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, sz) in presets.into_iter().enumerate() {
        let active = (terminal.font_size - sz).abs() < 0.2;
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("font-size-preset", idx), format!("{sz:.1} px"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetFontSize(sz), window, cx)),
        );
    }

    let cb_dec = on_action.clone();
    let dec_val = (terminal.font_size - 0.5).max(10.0);
    let cb_inc = on_action.clone();
    let inc_val = (terminal.font_size + 0.5).min(24.0);

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(comp.metrics.row_pad_x))
        .py(ui_rem(comp.metrics.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(7.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(AppSettingsKey::FontSizeSection)),
                )
                .child(
                    div().flex_shrink_0().child(
                        NumericStepper::new(
                            "font-size-stepper",
                            format!("{:.1} px", terminal.font_size),
                            IconName::Minus,
                            IconName::Plus,
                            comp,
                        )
                        .tooltips(
                            i18n.msg_shared(AppSettingsKey::TooltipDecrease),
                            i18n.msg_shared(AppSettingsKey::TooltipIncrease),
                        )
                        .size(ControlSize::Sm)
                        .min_value_width(52.0)
                        .can_decrement(terminal.font_size > 10.0)
                        .can_increment(terminal.font_size < 24.0)
                        .motion(*motion)
                        .on_decrement(move |window, cx| {
                            cb_dec(CoreTerminalAction::SetFontSize(dec_val), window, cx);
                        })
                        .on_increment(move |window, cx| {
                            cb_inc(CoreTerminalAction::SetFontSize(inc_val), window, cx);
                        }),
                    ),
                ),
        )
        .child(chips)
        .into_any_element()
}

pub(super) fn render_line_height_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [f32; 5] = [1.10, 1.20, 1.28, 1.45, 1.65];
    let mut chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, lh) in presets.into_iter().enumerate() {
        let active = (terminal.line_height - lh).abs() < 0.025;
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("lh-preset", idx), format!("{lh:.2}×"), comp)
                .size(ControlSize::Sm)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetLineHeight(lh), window, cx)),
        );
    }

    let cb_dec = on_action.clone();
    let dec_val = (((terminal.line_height - 0.04).max(1.10)) * 100.0).round() / 100.0;
    let cb_inc = on_action.clone();
    let inc_val = (((terminal.line_height + 0.04).min(1.80)) * 100.0).round() / 100.0;

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .px(ui_rem(comp.metrics.row_pad_x))
        .py(ui_rem(comp.metrics.row_pad_y))
        .flex()
        .flex_col()
        .gap(ui_rem(7.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(ui_rem(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(12.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(i18n.msg_shared(AppSettingsKey::FontLineHeightSection)),
                )
                .child(
                    div().flex_shrink_0().child(
                        NumericStepper::new(
                            "line-height-stepper",
                            format!("{:.2}×", terminal.line_height),
                            IconName::Minus,
                            IconName::Plus,
                            comp,
                        )
                        .tooltips(
                            i18n.msg_shared(AppSettingsKey::TooltipDecrease),
                            i18n.msg_shared(AppSettingsKey::TooltipIncrease),
                        )
                        .size(ControlSize::Sm)
                        .min_value_width(52.0)
                        .can_decrement(terminal.line_height > 1.10)
                        .can_increment(terminal.line_height < 1.80)
                        .motion(*motion)
                        .on_decrement(move |window, cx| {
                            cb_dec(CoreTerminalAction::SetLineHeight(dec_val), window, cx);
                        })
                        .on_increment(move |window, cx| {
                            cb_inc(CoreTerminalAction::SetLineHeight(inc_val), window, cx);
                        }),
                    ),
                ),
        )
        .child(chips)
        .into_any_element()
}

pub(super) fn render_cursor_style_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let shapes = [
        CursorShape::Block,
        CursorShape::Beam,
        CursorShape::Underline,
    ];
    let labels = [
        i18n.msg_shared(AppSettingsKey::CursorShapeBlock),
        i18n.msg_shared(AppSettingsKey::CursorShapeBeam),
        i18n.msg_shared(AppSettingsKey::CursorShapeUnderline),
    ];
    let active_idx = shapes
        .iter()
        .position(|&shape| shape == terminal.cursor_style)
        .unwrap_or(0);

    let items: Vec<SegmentedItem> = shapes
        .into_iter()
        .zip(labels)
        .enumerate()
        .map(|(idx, (shape, label))| {
            let glyph_color = if idx == active_idx {
                comp.accent
            } else {
                comp.text_muted
            };
            let geometric_glyph: AnyElement = match shape {
                CursorShape::Block => div()
                    .w(ui_rem(7.0))
                    .h(ui_rem(12.0))
                    .flex_shrink_0()
                    .rounded(ui_rem(1.5))
                    .bg(glyph_color)
                    .into_any_element(),
                CursorShape::Beam => div()
                    .w(ui_rem(2.0))
                    .h(ui_rem(13.0))
                    .flex_shrink_0()
                    .rounded(ui_rem(1.0))
                    .bg(glyph_color)
                    .into_any_element(),
                _ => div()
                    .w(ui_rem(9.0))
                    .h(ui_rem(12.0))
                    .flex_shrink_0()
                    .flex()
                    .items_end()
                    .child(
                        div()
                            .w_full()
                            .h(ui_rem(2.0))
                            .rounded(ui_rem(1.0))
                            .bg(glyph_color),
                    )
                    .into_any_element(),
            };
            SegmentedItem::new(label).leading(geometric_glyph)
        })
        .collect();

    let cb = on_action.clone();
    let track = SegmentedControl::new("cursor-style-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&shape) = shapes.get(idx) {
                cb(CoreTerminalAction::SetCursorStyle(shape), window, cx);
            }
        });

    SettingRow::new(
        "cursor-style-row",
        i18n.msg_shared(AppSettingsKey::CursorStyleSection),
        comp,
    )
    .stacked(true)
    .control(track)
    .motion(*motion)
    .into_any_element()
}

pub(super) fn render_cursor_blink_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_style = if terminal.cursor_blink {
        terminal.cursor_blink_style
    } else {
        CursorBlinkStyle::Solid
    };

    let styles = [
        CursorBlinkStyle::Solid,
        CursorBlinkStyle::StepBlink,
        CursorBlinkStyle::SmoothFade,
        CursorBlinkStyle::Pulse,
    ];
    let active_idx = styles.iter().position(|&s| s == active_style).unwrap_or(0);
    let items = vec![
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkSolid)),
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkStepBlink)),
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkSmoothFade)),
        SegmentedItem::new(i18n.msg_shared(CoreKey::CursorBlinkPulse)),
    ];
    let cb_style = on_action.clone();
    let track = SegmentedControl::new("cursor-blink-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&style) = styles.get(idx) {
                cb_style(CoreTerminalAction::SetCursorBlinkStyle(style), window, cx);
            }
        });

    let rate_presets: [u32; 4] = [300, 530, 800, 1000];
    let rate_disabled = !active_style.is_blinking();
    let mut rate_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, ms) in rate_presets.into_iter().enumerate() {
        let cb = on_action.clone();
        rate_chips = rate_chips.child(
            Chip::new(("blink-rate-preset", idx), format!("{ms} ms"), comp)
                .size(ControlSize::Sm)
                .active(terminal.cursor_blink_rate_ms == ms && !rate_disabled)
                .disabled(rate_disabled)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreTerminalAction::SetCursorBlinkRate(ms), window, cx);
                }),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .child(
            SettingRow::new(
                "cursor-blink-row",
                i18n.msg_shared(AppSettingsKey::CursorBlinkSection),
                comp,
            )
            .stacked(true)
            .control(track)
            .motion(*motion),
        )
        .child(
            div()
                .w_full()
                .border_t_1()
                .border_color(theme.divider_hairline)
                .child(
                    SettingRow::new(
                        "cursor-blink-rate-row",
                        i18n.msg_shared(AppSettingsKey::CursorBlinkRateSection),
                        comp,
                    )
                    .badge(if rate_disabled {
                        "—".to_string()
                    } else {
                        format!("{} ms", terminal.cursor_blink_rate_ms)
                    })
                    .indent(true)
                    .disabled(rate_disabled)
                    .stacked(true)
                    .control(rate_chips)
                    .motion(*motion),
                ),
        )
        .into_any_element()
}
