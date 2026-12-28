use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};
use pawsh_components::{
    Button, ButtonVariant, Chip, ControlSize, NumericStepper, SectionHeader, SegmentedControl,
    SegmentedItem, SettingRow, SettingsGroup, TextEditState, TextInput, ToggleRow,
};
#[cfg(target_os = "macos")]
use pawsh_config::OptionAsAlt;
use pawsh_config::{
    AudioBellMode, ClickToMoveCursorMode, ClipboardReadPolicy, MiddleClickAction,
    PasteSafetySettings, RightClickAction, TerminalSettings, UiSettings, WindowCloseBehavior,
};
use pawsh_core::{CoreKey, I18nSnapshot, Locale};
use pawsh_motion::MotionPolicy;
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::path::PathBuf;

use super::{
    CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState, TerminalAdvancedAction,
    dispatch_advanced_action,
};

#[cfg(target_os = "macos")]
pub(super) fn render_keyboard_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mode = terminal.option_as_alt;

    let items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltOff)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltLeft)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltRight)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltBoth)),
    ];
    let cb = on_action.clone();
    let segmented =
        SegmentedControl::new("term-option-as-alt-segmented", items, mode.to_index(), comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                cb(
                    CoreTerminalAction::SetOptionAsAlt(OptionAsAlt::from_index(idx)),
                    window,
                    cx,
                );
            });

    let desc_key = match mode {
        OptionAsAlt::None => AppSettingsKey::KeyboardOptionAsAltDescNone,
        OptionAsAlt::Left => AppSettingsKey::KeyboardOptionAsAltDescLeft,
        OptionAsAlt::Right => AppSettingsKey::KeyboardOptionAsAltDescRight,
        OptionAsAlt::Both => AppSettingsKey::KeyboardOptionAsAltDescBoth,
    };

    let group = SettingsGroup::new(comp).motion(*motion).child(
        SettingRow::new(
            "term-option-as-alt-row",
            i18n.msg_shared(AppSettingsKey::KeyboardOptionAsAltLabel),
            comp,
        )
        .subtitle(i18n.msg_shared(desc_key))
        .stacked(true)
        .control(segmented)
        .motion(*motion),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::KeyboardSection), comp)
                .icon(IconName::Keyboard),
        )
        .child(group)
        .into_any_element()
}

pub(super) fn render_clipboard_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;

    let cb_copy = on_action.clone();
    let next_copy = !terminal.copy_on_select;
    let cb_smart_c = on_action.clone();
    let next_smart_c = !terminal.smart_ctrl_c;
    let cb_ctrl_v = on_action.clone();
    let next_ctrl_v = !terminal.ctrl_v_paste;
    let cb_osc52 = on_action.clone();
    let next_osc52 = !terminal.osc52_clipboard;

    let rc_choices = [
        RightClickAction::ContextMenu,
        RightClickAction::QuickCopyPaste,
        RightClickAction::Paste,
    ];
    let rc_idx = rc_choices
        .iter()
        .position(|&a| a == terminal.right_click_action)
        .unwrap_or(0);
    let rc_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardRightClickContextMenu)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardRightClickQuickCopyPaste)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardRightClickPaste)),
    ];
    let cb_rc = on_action.clone();
    let right_click_segmented =
        SegmentedControl::new("term-right-click-segmented", rc_items, rc_idx, comp)
            .size(ControlSize::Xs)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                if let Some(&choice) = rc_choices.get(idx) {
                    cb_rc(CoreTerminalAction::SetRightClickAction(choice), window, cx);
                }
            });

    let mc_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickOff)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickPaste)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickContextMenu)),
    ];
    let cb_mc = on_action.clone();
    let middle_click_segmented = SegmentedControl::new(
        "term-middle-click-segmented",
        mc_items,
        terminal.middle_click_action.to_index(),
        comp,
    )
    .size(ControlSize::Xs)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_mc(
            CoreTerminalAction::SetMiddleClickAction(MiddleClickAction::from_index(idx)),
            window,
            cx,
        );
    });

    let click_cursor_alt_key = if cfg!(target_os = "macos") {
        AppSettingsKey::ClipboardClickMoveCursorOption
    } else {
        AppSettingsKey::ClipboardClickMoveCursorAlt
    };
    let click_cursor_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardClickMoveCursorOff)),
        SegmentedItem::new(i18n.msg_shared(click_cursor_alt_key)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardClickMoveCursorClick)),
    ];
    let cb_click_cursor = on_action.clone();
    let click_cursor_segmented = SegmentedControl::new(
        "term-click-move-cursor-segmented",
        click_cursor_items,
        terminal.click_to_move_cursor.to_index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_click_cursor(
            CoreTerminalAction::SetClickToMoveCursor(ClickToMoveCursorMode::from_index(idx)),
            window,
            cx,
        );
    });

    let mut group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            SettingRow::new(
                "term-right-click-row",
                i18n.msg_shared(AppSettingsKey::ClipboardRightClickLabel),
                comp,
            )
            .stacked(true)
            .control(right_click_segmented)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "term-middle-click-row",
                i18n.msg_shared(AppSettingsKey::ClipboardMiddleClickLabel),
                comp,
            )
            .stacked(true)
            .control(middle_click_segmented)
            .motion(*motion),
        )
        .child(
            SettingRow::new(
                "term-click-move-cursor-row",
                i18n.msg_shared(AppSettingsKey::ClipboardClickMoveCursorLabel),
                comp,
            )
            .stacked(true)
            .control(click_cursor_segmented)
            .motion(*motion),
        );

    group = group.child(
        ToggleRow::new(
            "toggle-copy-on-select",
            i18n.msg_shared(AppSettingsKey::ToggleCopyOnSelect),
            terminal.copy_on_select,
            comp,
        )
        .motion(*motion)
        .on_toggle(move |window, cx| {
            cb_copy(CoreTerminalAction::SetCopyOnSelect(next_copy), window, cx);
        }),
    );

    #[cfg(not(target_os = "macos"))]
    {
        group = group
            .child(
                ToggleRow::new(
                    "toggle-smart-ctrl-c",
                    i18n.msg_shared(AppSettingsKey::ToggleSmartCtrlC),
                    terminal.smart_ctrl_c,
                    comp,
                )
                .subtitle(i18n.msg_shared(AppSettingsKey::ToggleSmartCtrlCDesc))
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_smart_c(CoreTerminalAction::SetSmartCtrlC(next_smart_c), window, cx);
                }),
            )
            .child(
                ToggleRow::new(
                    "toggle-ctrl-v-paste",
                    i18n.msg_shared(AppSettingsKey::ToggleCtrlVPaste),
                    terminal.ctrl_v_paste,
                    comp,
                )
                .motion(*motion)
                .on_toggle(move |window, cx| {
                    cb_ctrl_v(CoreTerminalAction::SetCtrlVPaste(next_ctrl_v), window, cx);
                }),
            );
    }

    #[cfg(target_os = "macos")]
    let _ = (cb_smart_c, next_smart_c, cb_ctrl_v, next_ctrl_v);

    group = group.child(
        ToggleRow::new(
            "toggle-osc52-clipboard",
            i18n.msg_shared(AppSettingsKey::ToggleOsc52Clipboard),
            terminal.osc52_clipboard,
            comp,
        )
        .motion(*motion)
        .on_toggle(move |window, cx| {
            cb_osc52(
                CoreTerminalAction::SetOsc52Clipboard(next_osc52),
                window,
                cx,
            );
        }),
    );

    let policy_choices = [
        ClipboardReadPolicy::Disabled,
        ClipboardReadPolicy::Prompt,
        ClipboardReadPolicy::Allow,
    ];
    let policy_idx = policy_choices
        .iter()
        .position(|&p| p == terminal.clipboard_read_policy)
        .unwrap_or(0);
    let policy_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyDisabled)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyPrompt)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyAllow)),
    ];
    let osc52_read_segmented = SegmentedControl::new(
        "term-osc52-read-policy-segmented",
        policy_items,
        policy_idx,
        comp,
    )
    .size(ControlSize::Xs)
    .compact()
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        if let Some(&choice) = policy_choices.get(idx) {
            dispatch_advanced_action(
                TerminalAdvancedAction::SetClipboardReadPolicy(choice),
                window,
                cx,
            );
        }
    });

    group = group.child(
        SettingRow::new(
            "term-osc52-read-policy-row",
            i18n.msg_shared(AppSettingsKey::ClipboardReadPolicyLabel),
            comp,
        )
        .control(osc52_read_segmented)
        .motion(*motion),
    );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::ClipboardSection), comp)
                .icon(IconName::MousePointerClick),
        )
        .child(group)
        .into_any_element()
}

pub(super) fn render_paste_safety_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let safety = &terminal.paste_safety;

    let next_confirm = !safety.confirm_multiline;
    let next_skip_bracketed = !safety.skip_when_bracketed_paste;
    let next_always_protected = !safety.always_confirm_in_protected_env;

    let threshold = safety.multiline_threshold.clamp(
        PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
        PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
    );
    let dec_val = threshold
        .saturating_sub(1)
        .max(PasteSafetySettings::MIN_MULTILINE_THRESHOLD);
    let inc_val = threshold
        .saturating_add(1)
        .min(PasteSafetySettings::MAX_MULTILINE_THRESHOLD);

    let threshold_disabled = !safety.confirm_multiline;
    let threshold_presets: [usize; 4] = [2, 3, 5, 10];
    let mut preset_chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, lines) in threshold_presets.into_iter().enumerate() {
        let label = i18n.fmt_shared(AppSettingsKey::paste_safety_lines(lines));
        preset_chips = preset_chips.child(
            Chip::new(("paste-threshold-preset", idx), label, comp)
                .size(ControlSize::Sm)
                .active(threshold == lines && !threshold_disabled)
                .disabled(threshold_disabled)
                .motion(*motion)
                .on_click(move |window, cx| {
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetPasteMultilineThreshold(lines),
                        window,
                        cx,
                    );
                }),
        );
    }

    let threshold_display = i18n.fmt_shared(AppSettingsKey::paste_safety_lines(threshold));

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "toggle-paste-confirm-multiline",
                i18n.msg_shared(AppSettingsKey::PasteSafetyConfirmMultiline),
                safety.confirm_multiline,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteConfirmMultiline(next_confirm),
                    window,
                    cx,
                );
            }),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .pl(ui_rem(comp.metrics.row_indent_pl))
                .pr(ui_rem(comp.metrics.row_pad_x))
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
                                .text_color(if threshold_disabled {
                                    comp.disabled_text()
                                } else {
                                    theme.text
                                })
                                .child(i18n.msg_shared(AppSettingsKey::PasteSafetyThresholdLabel)),
                        )
                        .child(
                            div().flex_shrink_0().child(
                                NumericStepper::new(
                                    "paste-threshold-stepper",
                                    threshold_display,
                                    IconName::Minus,
                                    IconName::Plus,
                                    comp,
                                )
                                .tooltips(
                                    i18n.msg_shared(AppSettingsKey::TooltipDecrease),
                                    i18n.msg_shared(AppSettingsKey::TooltipIncrease),
                                )
                                .size(ControlSize::Sm)
                                .min_value_width(58.0)
                                .disabled(threshold_disabled)
                                .can_decrement(
                                    threshold > PasteSafetySettings::MIN_MULTILINE_THRESHOLD,
                                )
                                .can_increment(
                                    threshold < PasteSafetySettings::MAX_MULTILINE_THRESHOLD,
                                )
                                .motion(*motion)
                                .on_decrement(move |window, cx| {
                                    dispatch_advanced_action(
                                        TerminalAdvancedAction::SetPasteMultilineThreshold(dec_val),
                                        window,
                                        cx,
                                    );
                                })
                                .on_increment(move |window, cx| {
                                    dispatch_advanced_action(
                                        TerminalAdvancedAction::SetPasteMultilineThreshold(inc_val),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                        ),
                )
                .child(preset_chips),
        )
        .child(
            ToggleRow::new(
                "toggle-paste-skip-bracketed",
                i18n.msg_shared(AppSettingsKey::PasteSafetySkipBracketed),
                safety.skip_when_bracketed_paste,
                comp,
            )
            .indent(true)
            .disabled(threshold_disabled)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteSkipWhenBracketedPaste(next_skip_bracketed),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "toggle-paste-always-protected",
                i18n.msg_shared(AppSettingsKey::PasteSafetyAlwaysProtected),
                safety.always_confirm_in_protected_env,
                comp,
            )
            .indent(true)
            .disabled(threshold_disabled)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetPasteAlwaysConfirmInProtectedEnv(
                        next_always_protected,
                    ),
                    window,
                    cx,
                );
            }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::PasteSafetySection), comp)
                .icon(IconName::ShieldCheck),
        )
        .child(group)
        .into_any_element()
}

pub(super) fn render_audio_bell_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;

    let (active_idx, current_custom_path) = match &terminal.audio_bell {
        AudioBellMode::Off => (0usize, String::new()),
        AudioBellMode::System => (1usize, String::new()),
        AudioBellMode::Custom(path) => (2usize, path.to_string_lossy().into_owned()),
    };

    let bell_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AudioBellModeOff)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AudioBellModeSystem)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::AudioBellModeCustom)),
    ];

    let saved_path_for_switch = if !ui.audio_bell_path_input.text().trim().is_empty() {
        ui.audio_bell_path_input.text().trim().to_string()
    } else if !current_custom_path.is_empty() {
        current_custom_path.clone()
    } else {
        "bell.wav".to_string()
    };

    let bell_segmented =
        SegmentedControl::new("term-audio-bell-segmented", bell_items, active_idx, comp)
            .size(ControlSize::Xs)
            .compact()
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                let next_mode = match idx {
                    0 => AudioBellMode::Off,
                    1 => AudioBellMode::System,
                    _ => AudioBellMode::Custom(PathBuf::from(saved_path_for_switch.clone())),
                };
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellMode(next_mode),
                    window,
                    cx,
                );
            });

    let next_visual_bell = !terminal.visual_bell;
    let mut group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "term-visual-bell-toggle",
                i18n.msg_shared(AppSettingsKey::VisualBellTitle),
                terminal.visual_bell,
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::VisualBellSubtitle))
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetVisualBell(next_visual_bell),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "term-audio-bell-row",
                i18n.msg_shared(AppSettingsKey::AudioBellModeLabel),
                comp,
            )
            .stacked(true)
            .control(bell_segmented)
            .motion(*motion),
        );

    if matches!(terminal.audio_bell, AudioBellMode::Custom(_)) {
        let display_path = if ui.audio_bell_path_focused || !ui.audio_bell_path_input.is_empty() {
            ui.audio_bell_path_input.clone()
        } else {
            let mut seeded = TextEditState::default();
            seeded.set_text(current_custom_path);
            seeded
        };
        let pending_path = display_path.text().trim().to_string();

        let path_input = TextInput::from_state("audio-bell-path-input", &display_path, comp)
            .placeholder(i18n.msg_shared(AppSettingsKey::AudioBellPathPlaceholder))
            .focused(ui.audio_bell_path_focused)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
            .motion(*motion)
            .on_focus(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellPathInputFocus(true),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellPathInputSelection { anchor, cursor },
                    window,
                    cx,
                );
            })
            .on_clear(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::ClearAudioBellPathInput,
                    window,
                    cx,
                );
            });

        let apply_path_btn = Button::new(
            "apply-audio-bell-path-btn",
            i18n.msg_shared(AppSettingsKey::ActionApply),
            comp,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .disabled(pending_path.is_empty())
        .motion(*motion)
        .on_click(move |window, cx| {
            if !pending_path.is_empty() {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetAudioBellMode(AudioBellMode::Custom(PathBuf::from(
                        pending_path.clone(),
                    ))),
                    window,
                    cx,
                );
            }
        });

        group = group.child(
            SettingRow::new(
                "audio-bell-path-row",
                i18n.msg_shared(AppSettingsKey::AudioBellCustomFile),
                comp,
            )
            .indent(true)
            .stacked(true)
            .control(
                div()
                    .w_full()
                    .flex()
                    .items_stretch()
                    .gap(ui_rem(6.0))
                    .child(div().flex_1().min_w(ui_rem(0.0)).child(path_input))
                    .child(div().flex_shrink_0().child(apply_path_btn)),
            )
            .motion(*motion),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::AudioBellSection), comp)
                .icon(IconName::Bell),
        )
        .child(group)
        .into_any_element()
}

pub(super) fn render_window_and_title_section(
    terminal: &TerminalSettings,
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;

    let close_choices = [
        WindowCloseBehavior::ConfirmWhenActive,
        WindowCloseBehavior::ExitImmediately,
    ];
    let close_idx = close_choices
        .iter()
        .position(|&b| b == ui_settings.window_close_behavior)
        .unwrap_or(0);
    let close_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorConfirm)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorExitNow)),
    ];
    let cb_close = on_action.clone();
    let close_segmented =
        SegmentedControl::new("term-window-close-segmented", close_items, close_idx, comp)
            .size(ControlSize::Sm)
            .motion(*motion)
            .on_change(move |idx, window, cx| {
                if let Some(&choice) = close_choices.get(idx) {
                    cb_close(
                        CoreTerminalAction::SetWindowCloseBehavior(choice),
                        window,
                        cx,
                    );
                }
            });

    let cb_show_cmd = on_action.clone();
    let next_show_cmd = !terminal.show_running_command_in_title;

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            SettingRow::new(
                "term-window-close-row",
                i18n.msg_shared(AppSettingsKey::WindowCloseBehaviorLabel),
                comp,
            )
            .stacked(true)
            .control(close_segmented)
            .motion(*motion),
        )
        .child(
            ToggleRow::new(
                "toggle-show-running-command-in-title",
                i18n.msg_shared(AppSettingsKey::ToggleShowRunningCommandInTitle),
                terminal.show_running_command_in_title,
                comp,
            )
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_show_cmd(
                    CoreTerminalAction::SetShowRunningCommandInTitle(next_show_cmd),
                    window,
                    cx,
                );
            }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::WindowSection), comp)
                .icon(IconName::AppWindow),
        )
        .child(group)
        .into_any_element()
}

pub(super) fn render_language_section(
    ui_settings: &UiSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let active_locale = ui_settings.resolved_locale();
    let badge = if ui_settings.locale.is_none() {
        i18n.fmt_shared(AppSettingsKey::language_auto_hint(
            active_locale.native_name(),
        ))
    } else {
        SharedString::new_static(active_locale.native_name())
    };

    let available = Locale::available();
    let mut choices: Vec<Option<Locale>> = Vec::with_capacity(available.len() + 1);
    choices.push(None);
    let mut items: Vec<SegmentedItem> = Vec::with_capacity(available.len() + 1);
    items.push(SegmentedItem::new(
        i18n.msg_shared(CoreKey::LanguageFollowSystem),
    ));
    for loc in available {
        choices.push(Some(loc));
        items.push(SegmentedItem::new(loc.native_name()));
    }
    if let Some(configured) = ui_settings.locale
        && !choices.contains(&Some(configured))
    {
        choices.push(Some(configured));
        items.push(SegmentedItem::new(configured.native_name()));
    }
    let active_idx = choices
        .iter()
        .position(|&c| c == ui_settings.locale)
        .unwrap_or(0);
    let cb = on_action.clone();
    let segmented = SegmentedControl::new("term-language-segmented", items, active_idx, comp)
        .size(ControlSize::Sm)
        .motion(*motion)
        .on_change(move |idx, window, cx| {
            if let Some(&choice) = choices.get(idx) {
                cb(CoreTerminalAction::SetLocale(choice), window, cx);
            }
        });

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::LanguageSection), comp)
                .icon(IconName::Globe)
                .trailing(badge),
        )
        .child(
            SettingsGroup::new(comp).motion(*motion).child(
                div()
                    .w_full()
                    .px(ui_rem(comp.metrics.row_pad_x))
                    .py(ui_rem(comp.metrics.row_pad_y + 2.0))
                    .child(segmented),
            ),
        )
        .into_any_element()
}
