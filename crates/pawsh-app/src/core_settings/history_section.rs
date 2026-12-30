//! Core Preferences → Terminal → Command History & Ghost Text section (`P2.4`).
//!
//! Keeps `terminal_tab.rs` cleanly modular while exposing all Pawsh history controls:
//! - Record command history toggle (`history.enabled`)
//! - Fish-style inline ghost text toggle (`history.ghost_text_enabled`)
//! - Ctrl+R interception mode (`history.ctrl_r_mode = "intercept" | "off"`)
//! - Ignore leading space toggle (`history.ignore_space_prefix`)
//! - Retention cap presets (`10k`, `50k`, `100k`, `250k`)
//! - User-configurable exclude regex pattern editor with live validation error feedback
//! - Clear Local History button (triggers bilingual confirmation modal)

use crate::core_settings::terminal_tab::{
    CoreTerminalUiState, TerminalAdvancedAction, dispatch_advanced_action,
};
use crate::i18n::AppSettingsKey;
use gpui_kit::{AnyElement, IntoElement, ParentElement, Styled, div};
use pawsh_components::{
    Badge, Button, ButtonVariant, Chip, ControlSize, GroupRowPosition, IconButton, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextInput, ToggleRow, Tone,
};
use pawsh_config::{CtrlRMode, HistorySettings};
use pawsh_core::I18nSnapshot;
use pawsh_motion::MotionPolicy;
use pawsh_ui::icons::IconName;
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::{I18nUiExt, ui_rem};

const RETENTION_PRESETS: &[(usize, &str)] = &[
    (10_000, "10k"),
    (50_000, "50k"),
    (100_000, "100k"),
    (250_000, "250k"),
];

/// Renders the Command History & Ghost Text settings section inside Preferences → Terminal.
pub(crate) fn render_history_section(
    ui: &CoreTerminalUiState,
    history: &HistorySettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
) -> AnyElement {
    let comp = &theme.components;
    let next_enabled = !history.enabled;
    let next_ghost = !history.ghost_text_enabled;
    let next_space = !history.ignore_space_prefix;

    let ctrl_r_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::HistoryCtrlRModeIntercept)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::HistoryCtrlRModeOff)),
    ];
    let ctrl_r_seg = SegmentedControl::new(
        "history-ctrl-r-mode-seg",
        ctrl_r_items,
        history.ctrl_r_mode.to_index(),
        comp,
    )
    .size(ControlSize::Sm)
    .compact()
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        dispatch_advanced_action(
            TerminalAdvancedAction::SetHistoryCtrlRMode(CtrlRMode::from_index(idx)),
            window,
            cx,
        );
    });

    let mut retention_chips = div().flex().items_center().flex_wrap().gap(ui_rem(5.0));
    for (idx, &(cap, label)) in RETENTION_PRESETS.iter().enumerate() {
        retention_chips = retention_chips.child(
            Chip::new(("history-cap-preset", idx), label, comp)
                .size(ControlSize::Xs)
                .active(history.max_entries == cap)
                .motion(*motion)
                .on_click(move |window, cx| {
                    dispatch_advanced_action(
                        TerminalAdvancedAction::SetHistoryMaxEntries(cap),
                        window,
                        cx,
                    );
                }),
        );
    }

    // Exclude regex pattern input + chips
    let placeholder = i18n.msg_shared(AppSettingsKey::HistoryExcludePlaceholder);
    let mut exclude_input = TextInput::from_state(
        "history-exclude-regex-input",
        &ui.history_exclude_input,
        comp,
    )
    .placeholder(placeholder.clone())
    .a11y_label(placeholder)
    .size(ControlSize::Sm)
    .focused(ui.history_exclude_focused)
    .monospace(true)
    .clear_icon(IconName::Close)
    .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
    .motion(*motion)
    .on_focus(|window, cx| {
        dispatch_advanced_action(
            TerminalAdvancedAction::SetHistoryExcludeInputFocus(true),
            window,
            cx,
        );
    })
    .on_selection_change(|anchor, cursor, window, cx| {
        dispatch_advanced_action(
            TerminalAdvancedAction::SetHistoryExcludeInputSelection { anchor, cursor },
            window,
            cx,
        );
    });
    if !ui.history_exclude_input.is_empty() {
        exclude_input = exclude_input.on_clear(|window, cx| {
            dispatch_advanced_action(TerminalAdvancedAction::ClearHistoryExcludeInput, window, cx);
        });
    }

    let pending_pat = ui.history_exclude_input.text().trim().to_string();
    let can_add = !pending_pat.is_empty();
    let pat_to_add = pending_pat;
    let add_btn = Button::new(
        "history-exclude-add-btn",
        i18n.msg_shared(AppSettingsKey::HistoryExcludeAdd),
        comp,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Sm)
    .disabled(!can_add)
    .motion(*motion)
    .on_click(move |window, cx| {
        dispatch_advanced_action(
            TerminalAdvancedAction::AddHistoryExcludePattern(pat_to_add.clone()),
            window,
            cx,
        );
    });

    let mut exclude_controls = div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(6.0))
                .child(div().flex_1().min_w(ui_rem(0.0)).child(exclude_input))
                .child(div().flex_shrink_0().child(add_btn)),
        );

    if let Some(ref err) = ui.history_exclude_error {
        exclude_controls = exclude_controls.child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .text_size(ui_rem(11.0))
                .text_color(comp.danger)
                .child(err.clone()),
        );
    }

    if !history.exclude_patterns.is_empty() {
        let mut pat_list = div()
            .w_full()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(5.0));
        for (idx, pat) in history.exclude_patterns.iter().enumerate() {
            pat_list = pat_list.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(ui_rem(3.0))
                    .child(
                        Badge::new(pat.clone(), comp)
                            .tone(Tone::Neutral)
                            .monospace(true)
                            .max_width(240.0)
                            .size(ControlSize::Xs),
                    )
                    .child(
                        IconButton::new(("history-exclude-rm", idx), IconName::Close, comp)
                            .size(ControlSize::Xs)
                            .variant(ButtonVariant::Ghost)
                            .motion(*motion)
                            .on_click(move |window, cx| {
                                dispatch_advanced_action(
                                    TerminalAdvancedAction::RemoveHistoryExcludePattern(idx),
                                    window,
                                    cx,
                                );
                            }),
                    ),
            );
        }
        exclude_controls = exclude_controls.child(pat_list);
    }

    let exclude_row = SettingRow::new(
        "history-exclude-row",
        i18n.msg_shared(AppSettingsKey::HistoryExcludeTitle),
        comp,
    )
    .subtitle(i18n.msg_shared(AppSettingsKey::HistoryExcludeSubtitle))
    .stacked(true)
    .control(exclude_controls)
    .motion(*motion);

    let clear_btn = Button::new(
        "history-clear-open-confirm-btn",
        i18n.msg_shared(AppSettingsKey::HistoryClearButton),
        comp,
    )
    .variant(ButtonVariant::Danger)
    .size(ControlSize::Sm)
    .icon(IconName::Trash)
    .motion(*motion)
    .on_click(|window, cx| {
        dispatch_advanced_action(TerminalAdvancedAction::RequestClearHistory, window, cx);
    });

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "history-enabled-toggle",
                i18n.msg_shared(AppSettingsKey::HistoryEnabledTitle),
                history.enabled,
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::HistoryEnabledSubtitle))
            .group_position(GroupRowPosition::First)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetHistoryEnabled(next_enabled),
                    window,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "history-ghost-text-toggle",
                i18n.msg_shared(AppSettingsKey::HistoryGhostTextTitle),
                history.ghost_text_enabled,
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::HistoryGhostTextSubtitle))
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetHistoryGhostTextEnabled(next_ghost),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "history-ctrl-r-mode-row",
                i18n.msg_shared(AppSettingsKey::HistoryCtrlRModeTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::HistoryCtrlRModeSubtitle))
            .control(ctrl_r_seg)
            .motion(*motion),
        )
        .child(
            ToggleRow::new(
                "history-ignore-space-toggle",
                i18n.msg_shared(AppSettingsKey::HistoryIgnoreSpaceTitle),
                history.ignore_space_prefix,
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::HistoryIgnoreSpaceSubtitle))
            .group_position(GroupRowPosition::Middle)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                dispatch_advanced_action(
                    TerminalAdvancedAction::SetHistoryIgnoreSpacePrefix(next_space),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "history-max-entries-row",
                i18n.msg_shared(AppSettingsKey::HistoryMaxEntriesTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::HistoryMaxEntriesSubtitle))
            .control(retention_chips)
            .motion(*motion),
        )
        .child(exclude_row)
        .child(
            SettingRow::new(
                "history-clear-row",
                i18n.msg_shared(AppSettingsKey::HistoryClearTitle),
                comp,
            )
            .subtitle(i18n.fmt_shared(AppSettingsKey::history_clear_subtitle(
                ui.history_entry_count,
            )))
            .control(clear_btn)
            .motion(*motion),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::HistorySection), comp)
                .icon(IconName::Clock),
        )
        .child(group)
        .into_any_element()
}
