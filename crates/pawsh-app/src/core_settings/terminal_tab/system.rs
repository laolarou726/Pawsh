use crate::i18n::AppSettingsKey;
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, SharedString, Styled, div,
};
use pawsh_components::{
    Button, ButtonVariant, Chip, ControlSize, GroupRowPosition, SectionHeader, SettingRow,
    SettingsGroup, TextEditState, TextInput, ToggleRow, Tone,
};
use pawsh_config::{LogConfig, TerminalSettings};
use pawsh_core::{CoreKey, I18nSnapshot, LogLevel};
use pawsh_motion::MotionPolicy;
use pawsh_ui::I18nUiExt;
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::ResolvedTheme;
use pawsh_ui::ui_rem;
use std::path::Path;

use super::{CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState};

pub(super) fn render_scrollback_section(
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let presets: [(usize, &str); 4] = [
        (2_000, "2,000"),
        (10_000, "10,000"),
        (50_000, "50,000"),
        (100_000, "100,000"),
    ];
    let mut chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, (lines, label)) in presets.into_iter().enumerate() {
        let cb = on_action.clone();
        chips = chips.child(
            Chip::new(("scrollback-preset", idx), label, comp)
                .size(ControlSize::Sm)
                .active(terminal.scrollback_lines == lines)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb(CoreTerminalAction::SetScrollbackLines(lines), window, cx);
                }),
        );
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::ScrollbackSection), comp)
                .icon(IconName::History)
                .trailing(
                    i18n.fmt_shared(AppSettingsKey::scrollback_lines(terminal.scrollback_lines)),
                ),
        )
        .child(
            SettingsGroup::new(comp).motion(*motion).child(
                div()
                    .w_full()
                    .px(ui_rem(comp.metrics.row_pad_x))
                    .py(ui_rem(comp.metrics.row_pad_y + 2.0))
                    .child(chips),
            ),
        )
        .into_any_element()
}

pub(super) fn render_logging_section(
    ui: &CoreTerminalUiState,
    log_config: &LogConfig,
    log_dir: &Path,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let cb_toggle = on_action.clone();
    let next_enabled = !log_config.enabled;

    let levels = [
        (LogLevel::Error, AppSettingsKey::LoggingLevelError),
        (LogLevel::Warn, AppSettingsKey::LoggingLevelWarn),
        (LogLevel::Info, AppSettingsKey::LoggingLevelInfo),
        (LogLevel::Debug, AppSettingsKey::LoggingLevelDebug),
        (LogLevel::Trace, AppSettingsKey::LoggingLevelTrace),
    ];

    let mut level_chips = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(5.0));
    for (idx, (lvl, key)) in levels.into_iter().enumerate() {
        let cb = on_action.clone();
        level_chips = level_chips.child(
            Chip::new(("log-level-preset", idx), i18n.msg_shared(key), comp)
                .size(ControlSize::Sm)
                .active(log_config.level == lvl && log_config.enabled)
                .disabled(!log_config.enabled)
                .motion(*motion)
                .on_click(move |window, cx| cb(CoreTerminalAction::SetLogLevel(lvl), window, cx)),
        );
    }

    let is_custom_dir = log_config.is_custom_log_dir();
    let saved_custom_str = log_config
        .normalized_log_dir()
        .map_or_default(|p| p.to_string_lossy().into_owned());
    let display_log_dir = if ui.log_dir_focused || ui.log_dir_dirty || ui.log_dir_error.is_some() {
        ui.log_dir_input.clone()
    } else if !saved_custom_str.is_empty() {
        TextEditState::new(saved_custom_str.clone())
    } else {
        TextEditState::default()
    };

    let pending_raw = display_log_dir.text().to_string();
    let pending_trimmed = pending_raw.trim().to_string();
    let has_pending_change = pending_trimmed != saved_custom_str;
    let can_apply = has_pending_change || ui.log_dir_error.is_some();

    let default_placeholder: SharedString = if let Some(ref default_dir) = ui.default_log_dir {
        SharedString::from(default_dir.display().to_string())
    } else if !is_custom_dir {
        SharedString::from(log_dir.display().to_string())
    } else {
        i18n.msg_shared(AppSettingsKey::LoggingDirPlaceholder)
    };

    let cb_focus = on_action.clone();
    let cb_select = on_action.clone();
    let cb_clear = on_action.clone();
    let log_dir_input = TextInput::from_state("log-dir-input", &display_log_dir, comp)
        .placeholder(default_placeholder)
        .focused(ui.log_dir_focused)
        .invalid(ui.log_dir_error.is_some())
        .monospace(true)
        .size(ControlSize::Sm)
        .clear_icon(IconName::Close)
        .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
        .motion(*motion)
        .on_focus(move |window, cx| {
            cb_focus(CoreTerminalAction::SetLogDirInputFocus(true), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            cb_select(
                CoreTerminalAction::SetLogDirInputSelection { anchor, cursor },
                window,
                cx,
            );
        })
        .on_clear(move |window, cx| {
            cb_clear(CoreTerminalAction::ClearLogDirInput, window, cx);
        });

    let cb_apply = on_action.clone();
    let apply_btn = Button::new(
        "apply-log-dir-btn",
        i18n.msg_shared(AppSettingsKey::ActionApply),
        comp,
    )
    .variant(ButtonVariant::Subtle)
    .size(ControlSize::Sm)
    .disabled(!can_apply)
    .motion(*motion)
    .on_click(move |window, cx| {
        let normalized = LogConfig::normalize_log_dir(&pending_raw);
        cb_apply(CoreTerminalAction::SetLogDir(normalized), window, cx);
    });

    let cb_browse = on_action.clone();
    let browse_btn = Button::new(
        "browse-log-dir-btn",
        i18n.msg_shared(AppSettingsKey::LoggingDirBrowse),
        comp,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Sm)
    .icon(IconName::Folder)
    .motion(*motion)
    .on_click(move |window, cx| {
        cb_browse(CoreTerminalAction::BrowseLogDir, window, cx);
    });

    let cb_open = on_action.clone();
    let open_btn = Button::new(
        "open-logs-dir-btn",
        i18n.msg_shared(CoreKey::LoggingOpenDir),
        comp,
    )
    .variant(ButtonVariant::Secondary)
    .size(ControlSize::Sm)
    .icon(IconName::FolderOpen)
    .motion(*motion)
    .on_click(move |window, cx| {
        cb_open(CoreTerminalAction::OpenLogsDirectory, window, cx);
    });

    let mut action_row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(ui_rem(6.0))
        .child(browse_btn)
        .child(open_btn);

    if is_custom_dir {
        let cb_reset = on_action.clone();
        action_row = action_row.child(
            Button::new(
                "reset-log-dir-btn",
                i18n.msg_shared(AppSettingsKey::LoggingDirReset),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Sm)
            .icon(IconName::RotateCcw)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_reset(CoreTerminalAction::ResetLogDir, window, cx);
            }),
        );
    }

    let mut dir_control = div()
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
                .child(div().flex_1().min_w(ui_rem(0.0)).child(log_dir_input))
                .child(div().flex_shrink_0().child(apply_btn)),
        )
        .child(action_row);

    if let Some(ref err_msg) = ui.log_dir_error {
        let (bg, fg, border) = comp.tone_colors(Tone::Danger);
        dir_control = dir_control.child(
            div()
                .id("log-dir-error-hint")
                .w_full()
                .px(ui_rem(8.0))
                .py(ui_rem(6.0))
                .rounded(ui_rem(comp.radius_sm))
                .bg(bg)
                .border_1()
                .border_color(border)
                .flex()
                .items_start()
                .gap(ui_rem(6.0))
                .child(div().flex_shrink_0().pt(ui_rem(1.0)).child(render_icon(
                    IconName::AlertCircle,
                    ICON_SM,
                    fg,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(fg)
                        .child(err_msg.clone()),
                ),
        );
    } else if let Some(ref status_msg) = ui.log_dir_status {
        let (_, fg, _) = comp.tone_colors(Tone::Success);
        dir_control = dir_control.child(
            div()
                .id("log-dir-status-hint")
                .w_full()
                .flex()
                .items_center()
                .gap(ui_rem(5.0))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(render_icon(IconName::Check, 12.0, fg)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .text_size(ui_rem(11.0))
                        .text_color(fg)
                        .child(status_msg.clone()),
                ),
        );
    }

    let dir_display = log_dir.display().to_string();
    let mut dir_row = SettingRow::new(
        "log-dir-row",
        i18n.msg_shared(AppSettingsKey::LoggingDirLabel),
        comp,
    )
    .subtitle(dir_display)
    .stacked(true)
    .control(dir_control)
    .motion(*motion);
    if is_custom_dir {
        dir_row = dir_row.badge(i18n.msg_shared(CoreKey::CommonCustom));
    }

    let group = SettingsGroup::new(comp)
        .motion(*motion)
        .child(
            ToggleRow::new(
                "toggle-file-logging",
                i18n.msg_shared(AppSettingsKey::LoggingEnabled),
                log_config.enabled,
                comp,
            )
            .group_position(GroupRowPosition::First)
            .motion(*motion)
            .on_toggle(move |window, cx| {
                cb_toggle(
                    CoreTerminalAction::SetLoggingEnabled(next_enabled),
                    window,
                    cx,
                );
            }),
        )
        .child(
            SettingRow::new(
                "log-level-row",
                i18n.msg_shared(CoreKey::LoggingLevel),
                comp,
            )
            .indent(true)
            .disabled(!log_config.enabled)
            .stacked(true)
            .control(level_chips)
            .motion(*motion),
        )
        .child(dir_row);

    let active_level_key = match log_config.level {
        LogLevel::Error => AppSettingsKey::LoggingLevelError,
        LogLevel::Warn => AppSettingsKey::LoggingLevelWarn,
        LogLevel::Info => AppSettingsKey::LoggingLevelInfo,
        LogLevel::Debug => AppSettingsKey::LoggingLevelDebug,
        LogLevel::Trace => AppSettingsKey::LoggingLevelTrace,
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::LoggingSection), comp)
                .icon(IconName::FileText)
                .trailing(i18n.msg_shared(active_level_key)),
        )
        .child(group)
        .into_any_element()
}

pub(super) fn render_setup_wizard_section(
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
    on_search_action: Option<&crate::core_settings::CoreSettingsSearchCallback>,
) -> AnyElement {
    let comp = &theme.components;
    let cb_open = on_action.clone();
    let mut group = SettingsGroup::new(comp).motion(*motion).child(
        SettingRow::new(
            "open-setup-wizard-row",
            i18n.msg_shared(AppSettingsKey::OobeRunBtn),
            comp,
        )
        .subtitle(i18n.msg_shared(AppSettingsKey::OobeDesc))
        .control(
            Button::new(
                "open-setup-wizard-btn",
                i18n.msg_shared(AppSettingsKey::OobeRunBtn),
                comp,
            )
            .variant(ButtonVariant::Subtle)
            .size(ControlSize::Sm)
            .icon(IconName::Sliders)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_open(CoreTerminalAction::OpenSetupWizard, window, cx);
            }),
        )
        .motion(*motion),
    );

    if let Some(search_cb) = on_search_action {
        let cb_jump = std::rc::Rc::clone(search_cb);
        let target_title = i18n
            .msg(AppSettingsKey::AboutSettingsBundleTitle)
            .into_owned();
        group = group.child(
            SettingRow::new(
                "term-quick-link-backup-row",
                i18n.msg_shared(AppSettingsKey::QuickLinkBackupTitle),
                comp,
            )
            .subtitle(i18n.msg_shared(AppSettingsKey::QuickLinkBackupDesc))
            .control(
                Button::new(
                    "term-quick-link-backup-btn",
                    i18n.msg_shared(AppSettingsKey::QuickLinkBackupBtn),
                    comp,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::Download)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb_jump(
                        crate::core_settings::CoreSettingsSearchAction::ActivateResult(
                            crate::core_settings::SettingsSearchJumpTarget {
                                tab_id: crate::core_settings::TAB_ABOUT.to_string(),
                                anchor_id: Some("settings_management".to_string()),
                                title: target_title.clone(),
                                prefill_sub_query: None,
                            },
                        ),
                        window,
                        cx,
                    );
                }),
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
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::OobeSection), comp)
                .icon(IconName::Sliders),
        )
        .child(group)
        .into_any_element()
}
