//! Modular **Emulation & Readability** card inside Preferences → Terminal (`P2.5`).
//!
//! Exposes:
//! - Configurable `TERM` (`terminal.term`) with preset chips (`xterm-256color`, `pawsh`, `xterm-direct`)
//! - Custom double-click `Word Separators` (`terminal.word_separators`) + Reset button
//! - `East Asian Ambiguous Width` segmented control (`Narrow` / `Wide`)
//! - `Minimum Contrast` WCAG floor preset chips (`Off`, `4.5 AA`, `7.0 AAA`) + stepper (`1.0..=21.0`)
//! - `Experimental Bidi / RTL` opt-in toggle (`terminal.experimental_bidi`)

use crate::core_settings::terminal_tab::{
    CoreTerminalUiState, TerminalAdvancedAction, TerminalAdvancedActionHandler,
};
use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, App, IntoElement, ParentElement, Styled, Window, div};
use pawsh_components::{
    Button, ButtonVariant, Chip, ControlSize, GroupRowPosition, NumericStepper, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextInput, ToggleRow,
};
use pawsh_config::{TerminalSettings, default_word_separators};
use pawsh_core::{AmbiguousWidth, I18nSnapshot};
use pawsh_motion::MotionPolicy;
use pawsh_ui::{I18nUiExt, IconName, ResolvedTheme, ui_rem};

fn dispatch_advanced(action: TerminalAdvancedAction, window: &mut Window, cx: &mut App) {
    if let Some(handler) = cx.try_global::<TerminalAdvancedActionHandler>().cloned() {
        (handler.0)(action, window, cx);
    }
}

/// Renders the **Emulation & Readability** settings section inside Preferences → Terminal.
pub fn render_emulation_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;

    // 1. TERM setting with preset chips + text input
    let active_term = terminal.effective_term();
    let term_chips = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .children(
            TerminalSettings::TERM_PRESETS
                .iter()
                .enumerate()
                .map(|(idx, &preset)| {
                    let is_active = active_term == preset;
                    Chip::new(("term-env-preset", idx), preset, comp)
                        .size(ControlSize::Xs)
                        .bordered(true)
                        .active(is_active)
                        .motion(*motion)
                        .on_click(move |window, cx| {
                            dispatch_advanced(
                                TerminalAdvancedAction::SetTerm(preset.to_string()),
                                window,
                                cx,
                            );
                        })
                }),
        );

    let term_display = if ui.term_focused || !ui.term_input.is_empty() {
        ui.term_input.clone()
    } else {
        pawsh_components::TextEditState::new(active_term)
    };
    let term_input_box = div().w(ui_rem(200.0)).flex_shrink_0().child(
        TextInput::from_state("term-env-input", &term_display, comp)
            .placeholder(i18n.msg_shared(AppSettingsKey::TerminalTermPlaceholder))
            .size(ControlSize::Sm)
            .focused(ui.term_focused)
            .clear_icon(IconName::Close)
            .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
            .motion(*motion)
            .on_focus(move |window, cx| {
                dispatch_advanced(TerminalAdvancedAction::SetTermInputFocus(true), window, cx);
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                dispatch_advanced(
                    TerminalAdvancedAction::SetTermInputSelection { anchor, cursor },
                    window,
                    cx,
                );
            })
            .on_clear(move |window, cx| {
                dispatch_advanced(TerminalAdvancedAction::ClearTermInput, window, cx);
            }),
    );

    // 2. Word separators text input + Reset button
    let sep_display = if ui.word_separators_focused || !ui.word_separators_input.is_empty() {
        ui.word_separators_input.clone()
    } else {
        pawsh_components::TextEditState::new(terminal.word_separators.clone())
    };
    let sep_is_default = terminal.word_separators == default_word_separators();
    let mut sep_controls = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(160.0))
                .max_w(ui_rem(280.0))
                .child(
                    TextInput::from_state("word-separators-input", &sep_display, comp)
                        .placeholder(default_word_separators())
                        .size(ControlSize::Sm)
                        .focused(ui.word_separators_focused)
                        .clear_icon(IconName::Close)
                        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
                        .motion(*motion)
                        .on_focus(move |window, cx| {
                            dispatch_advanced(
                                TerminalAdvancedAction::SetWordSeparatorsInputFocus(true),
                                window,
                                cx,
                            );
                        })
                        .on_selection_change(move |anchor, cursor, window, cx| {
                            dispatch_advanced(
                                TerminalAdvancedAction::SetWordSeparatorsInputSelection {
                                    anchor,
                                    cursor,
                                },
                                window,
                                cx,
                            );
                        })
                        .on_clear(move |window, cx| {
                            dispatch_advanced(
                                TerminalAdvancedAction::ClearWordSeparatorsInput,
                                window,
                                cx,
                            );
                        }),
                ),
        );
    if !sep_is_default {
        sep_controls = sep_controls.child(
            Button::new(
                "word-separators-reset",
                i18n.msg_shared(AppSettingsKey::WordSeparatorsReset),
                comp,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_click(move |window, cx| {
                dispatch_advanced(TerminalAdvancedAction::ResetWordSeparators, window, cx);
            }),
        );
    }

    // 3. Unicode East Asian Ambiguous width segmented control
    let ambig_seg = SegmentedControl::new(
        "ambiguous-width-seg",
        vec![
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AmbiguousWidthNarrow)),
            SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AmbiguousWidthWide)),
        ],
        usize::from(terminal.ambiguous_width.is_wide()),
        comp,
    )
    .size(ControlSize::Sm)
    .compact()
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        let next = if idx == 1 {
            AmbiguousWidth::Wide
        } else {
            AmbiguousWidth::Narrow
        };
        dispatch_advanced(TerminalAdvancedAction::SetAmbiguousWidth(next), window, cx);
    });

    // 4. Minimum contrast preset chips (Off / 4.5 AA / 7.0 AAA) + 0.5-step NumericStepper
    let min_contrast = terminal.effective_minimum_contrast();
    let contrast_presets: [(f32, u16, AppSettingsKey); 3] = [
        (1.0, 10, AppSettingsKey::MinimumContrastOff),
        (4.5, 45, AppSettingsKey::MinimumContrastAa),
        (7.0, 70, AppSettingsKey::MinimumContrastAaa),
    ];
    let contrast_chips = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .gap(ui_rem(5.0))
        .children(contrast_presets.into_iter().enumerate().map(
            |(idx, (val, tenths, label_key))| {
                let active = (min_contrast - val).abs() < 0.05;
                Chip::new(
                    ("min-contrast-preset", idx),
                    i18n.msg_shared(label_key),
                    comp,
                )
                .size(ControlSize::Xs)
                .bordered(true)
                .active(active)
                .motion(*motion)
                .on_click(move |window, cx| {
                    dispatch_advanced(
                        TerminalAdvancedAction::SetMinimumContrastTenths(tenths),
                        window,
                        cx,
                    );
                })
            },
        ));

    let contrast_display = if min_contrast <= 1.01 {
        i18n.msg(AppSettingsKey::MinimumContrastOff).into_owned()
    } else {
        format!("{min_contrast:.1}:1")
    };
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped finite minimum_contrast in 1.0..=21.0 scaled by 10 fits cleanly in u16"
    )]
    let current_tenths = (min_contrast * 10.0).round().clamp(10.0, 210.0) as u16;
    let contrast_stepper = NumericStepper::new(
        "min-contrast-stepper",
        contrast_display,
        IconName::Minus,
        IconName::Plus,
        comp,
    )
    .size(ControlSize::Sm)
    .can_decrement(current_tenths > 10)
    .can_increment(current_tenths < 210)
    .motion(*motion)
    .on_decrement(move |window, cx| {
        let next = current_tenths.saturating_sub(5).max(10);
        dispatch_advanced(
            TerminalAdvancedAction::SetMinimumContrastTenths(next),
            window,
            cx,
        );
    })
    .on_increment(move |window, cx| {
        let next = current_tenths.saturating_add(5).min(210);
        dispatch_advanced(
            TerminalAdvancedAction::SetMinimumContrastTenths(next),
            window,
            cx,
        );
    });

    // 5. Experimental Bidi / RTL toggle
    let bidi_enabled = terminal.experimental_bidi;
    let bidi_row = ToggleRow::new(
        "experimental-bidi-toggle",
        i18n.msg_shared(AppSettingsKey::ExperimentalBidiTitle),
        bidi_enabled,
        comp,
    )
    .subtitle(i18n.msg_shared(AppSettingsKey::ExperimentalBidiDesc))
    .group_position(GroupRowPosition::Last)
    .motion(*motion)
    .on_toggle(move |window, cx| {
        dispatch_advanced(
            TerminalAdvancedAction::SetExperimentalBidi(!bidi_enabled),
            window,
            cx,
        );
    });

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            SettingRow::new(
                "term-env-row",
                i18n.msg_shared(AppSettingsKey::TerminalTermTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::TerminalTermDesc))
            .stacked(true)
            .control(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(ui_rem(8.0))
                    .child(term_input_box)
                    .child(term_chips),
            )
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "word-separators-row",
                i18n.msg_shared(AppSettingsKey::WordSeparatorsTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::WordSeparatorsDesc))
            .stacked(true)
            .control(sep_controls)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "ambiguous-width-row",
                i18n.msg_shared(AppSettingsKey::AmbiguousWidthTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::AmbiguousWidthDesc))
            .control(ambig_seg)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "min-contrast-row",
                i18n.msg_shared(AppSettingsKey::MinimumContrastTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::MinimumContrastDesc))
            .control(contrast_stepper)
            .footer(contrast_chips)
            .motion(*motion),
        )
        .child(bidi_row);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::EmulationSection), comp)
                .icon(IconName::Cpu),
        )
        .child(group)
        .into_any_element()
}
