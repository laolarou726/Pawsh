use crate::i18n::AppSettingsKey;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div,
};
use pawsh_components::{
    Badge, Button, ButtonVariant, ControlSize, GroupRowPosition, IconButton, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextEditState, TextInput, Tone,
};
use pawsh_config::{NewSessionWorkingDirMode, TerminalSettings};
use pawsh_core::{CoreKey, I18nSnapshot};
use pawsh_motion::{MotionPolicy, MotionTokens, SmoothScrollExt, lerp_hsla, with_hover_motion};
use pawsh_term::{LocalProfileCatalog, LocalProfileKind};
use pawsh_ui::icons::{ICON_SM, IconName, render_icon};
use pawsh_ui::theme_runtime::{ResolvedTheme, rgb_to_hsla};
use pawsh_ui::{I18nUiExt, WhenExt, ui_rem};

use super::{CoreTerminalAction, CoreTerminalCallback, CoreTerminalUiState};

pub(super) fn render_default_profile_section(
    terminal: &TerminalSettings,
    catalog: &LocalProfileCatalog,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let count = catalog.profiles.len();
    let badge = if catalog.has_windows_terminal_profiles() {
        i18n.fmt_shared(AppSettingsKey::profiles_source_wt(count))
    } else {
        i18n.fmt_shared(AppSettingsKey::profiles_source_system(count))
    };

    let cb_refresh = on_action.clone();
    let header = SectionHeader::new(i18n.msg_shared(AppSettingsKey::ProfilesSection), comp)
        .icon(IconName::Terminal)
        .badge(Badge::new(badge, comp))
        .trailing_element(
            Button::new(
                "profiles-settings-refresh",
                i18n.msg_shared(AppSettingsKey::ProfilesRefresh),
                comp,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .icon(IconName::RefreshCw)
            .motion(*motion)
            .on_click(move |window, cx| {
                cb_refresh(CoreTerminalAction::RefreshLocalProfiles, window, cx);
            }),
        );

    let mut list = div()
        .id("default-profile-list")
        .w_full()
        .max_h(ui_rem(220.0))
        .overflow_y_scroll()
        .rounded(ui_rem(comp.radius_md))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .flex()
        .flex_col();

    let hover_animated = motion.enabled
        && motion.control_transitions
        && !motion
            .scale_duration(MotionTokens::DEFAULT.hover_enter)
            .is_zero();
    let inner_r = GroupRowPosition::inner_radius_for_scale(comp.radius_md, comp.ui_scale, 1.0);
    let total_rows = 1 + catalog.profiles.len().max(1);
    let auto_pos = GroupRowPosition::from_index(0, total_rows);

    let is_auto = terminal.default_profile.is_none();
    let cb_auto = on_action.clone();
    let accent_hover_bg = comp.accent_subtle_hover();
    let auto_base_bg = if is_auto {
        theme.accent_subtle_bg
    } else {
        rgb_to_hsla(theme.palette.colors.surface, 0.0)
    };
    let auto_hover_bg = if is_auto {
        accent_hover_bg
    } else {
        theme.control_hover_bg
    };
    let auto_label = i18n.msg_shared(AppSettingsKey::ProfilesAutoDefault);
    let auto_accent = theme.accent;
    let auto_text = theme.text;
    let auto_muted = theme.text_muted;
    list = list.child(with_hover_motion(
        "profile-default-auto-hover",
        true,
        motion,
        move |hover_t| {
            auto_pos
                .apply_corners(
                    div()
                        .id("profile-default-auto")
                        .w_full()
                        .min_h(ui_rem(34.0))
                        .px(ui_rem(9.0))
                        .py(ui_rem(6.0))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(ui_rem(8.0))
                        .bg(lerp_hsla(auto_base_bg, auto_hover_bg, hover_t))
                        .when(!hover_animated, |d| d.hover(move |s| s.bg(auto_hover_bg)))
                        .cursor_pointer(),
                    inner_r,
                )
                .on_click(move |_, window, cx| {
                    cb_auto(CoreTerminalAction::SetDefaultProfile(None), window, cx);
                })
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(ui_rem(7.0))
                        .min_w(ui_rem(0.0))
                        .child(render_icon(
                            IconName::Terminal,
                            13.0,
                            if is_auto { auto_accent } else { auto_muted },
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .font_weight(if is_auto {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if is_auto { auto_text } else { auto_muted })
                                .whitespace_nowrap()
                                .truncate()
                                .child(auto_label),
                        ),
                )
                .child(if is_auto {
                    render_icon(IconName::Check, ICON_SM, auto_accent).into_any_element()
                } else {
                    div()
                        .w(ui_rem(ICON_SM))
                        .h(ui_rem(ICON_SM))
                        .flex_shrink_0()
                        .into_any_element()
                })
        },
    ));

    if catalog.profiles.is_empty() {
        list = list.child(
            div()
                .w_full()
                .px(ui_rem(9.0))
                .py(ui_rem(8.0))
                .border_t_1()
                .border_color(theme.divider_hairline)
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(i18n.msg_shared(AppSettingsKey::ProfilesEmpty)),
        );
    } else {
        for (idx, profile) in catalog.profiles.iter().enumerate() {
            let row_pos = GroupRowPosition::from_index(idx + 1, total_rows);
            let selected = terminal
                .default_profile
                .as_deref()
                .is_some_and(|pref| pref.eq_ignore_ascii_case(&profile.id));
            let has_custom_appearance =
                profile.appearance.as_ref().is_some_and(|ov| !ov.is_empty());
            let cb_sel = on_action.clone();
            let cb_customize = on_action.clone();
            let pid = profile.id.clone();
            let pid_customize = profile.id.clone();
            let customize_tooltip = i18n.msg_shared(AppSettingsKey::ProfileAppearanceCustomize);
            let custom_badge_label = i18n.msg_shared(AppSettingsKey::ProfileAppearanceCustomBadge);
            let row_motion = *motion;
            let icon_color = match profile.kind {
                LocalProfileKind::PowerShell => rgb_to_hsla(theme.palette.ansi.blue, 1.0),
                LocalProfileKind::Wsl => comp.warning,
                LocalProfileKind::VisualStudio => rgb_to_hsla(theme.palette.ansi.magenta, 1.0),
                LocalProfileKind::Conda => rgb_to_hsla(theme.palette.ansi.green, 1.0),
                LocalProfileKind::GitBash => rgb_to_hsla(theme.palette.ansi.cyan, 1.0),
                LocalProfileKind::CommandPrompt
                | LocalProfileKind::UnixShell
                | LocalProfileKind::Custom => theme.text_muted,
            };

            let row_base_bg = if selected {
                theme.accent_subtle_bg
            } else {
                rgb_to_hsla(theme.palette.colors.surface, 0.0)
            };
            let row_hover_bg = if selected {
                accent_hover_bg
            } else {
                theme.control_hover_bg
            };
            let divider_hairline = theme.divider_hairline;
            let row_text = theme.text;
            let row_muted = theme.text_muted;
            let row_accent = theme.accent;
            let profile_name = profile.name.clone();
            let profile_kind = profile.kind;
            let kind_label = profile_kind.label();
            let comp_copy = *comp;

            list = list.child(with_hover_motion(
                ("profile-default-row-hover", idx),
                true,
                motion,
                move |hover_t| {
                    let mut left_cluster = div()
                        .id(("profile-default-row-select", idx))
                        .flex()
                        .items_center()
                        .gap(ui_rem(7.0))
                        .flex_1()
                        .min_w(ui_rem(0.0))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            cb_sel(
                                CoreTerminalAction::SetDefaultProfile(Some(pid.clone())),
                                window,
                                cx,
                            );
                        })
                        .child(render_icon(
                            crate::workbench::titlebar::local_profile_icon(profile_kind),
                            13.0,
                            icon_color,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w(ui_rem(0.0))
                                .text_size(ui_rem(11.5))
                                .font_weight(if selected {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if selected { row_text } else { row_muted })
                                .whitespace_nowrap()
                                .truncate()
                                .child(profile_name),
                        )
                        .child(
                            div()
                                .flex_shrink_0()
                                .child(Badge::new(kind_label, &comp_copy)),
                        );
                    if has_custom_appearance {
                        left_cluster = left_cluster.child(
                            div().flex_shrink_0().child(
                                Badge::new(custom_badge_label, &comp_copy)
                                    .tone(Tone::Accent)
                                    .icon(IconName::Palette)
                                    .size(ControlSize::Xs),
                            ),
                        );
                    }

                    let cb_edit = cb_customize.clone();
                    let edit_pid = pid_customize.clone();
                    row_pos
                        .apply_corners(
                            div()
                                .id(("profile-default-row", idx))
                                .w_full()
                                .min_h(ui_rem(34.0))
                                .px(ui_rem(9.0))
                                .py(ui_rem(6.0))
                                .border_t_1()
                                .border_color(divider_hairline)
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(ui_rem(6.0))
                                .bg(lerp_hsla(row_base_bg, row_hover_bg, hover_t))
                                .when(!hover_animated, |d| d.hover(move |s| s.bg(row_hover_bg))),
                            inner_r,
                        )
                        .child(left_cluster)
                        .child(
                            div()
                                .flex_shrink_0()
                                .flex()
                                .items_center()
                                .gap(ui_rem(4.0))
                                .child(
                                    IconButton::new(
                                        ("profile-appearance-edit-btn", idx),
                                        IconName::Palette,
                                        &comp_copy,
                                    )
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(ICON_SM - 1.0)
                                    .active(has_custom_appearance)
                                    .tooltip(customize_tooltip)
                                    .motion(row_motion)
                                    .on_click(
                                        move |window, cx| {
                                            cb_edit(
                                                CoreTerminalAction::OpenProfileAppearanceEditor(
                                                    edit_pid.clone(),
                                                ),
                                                window,
                                                cx,
                                            );
                                        },
                                    ),
                                )
                                .child(if selected {
                                    render_icon(IconName::Check, ICON_SM, row_accent)
                                        .into_any_element()
                                } else {
                                    div()
                                        .w(ui_rem(ICON_SM))
                                        .h(ui_rem(ICON_SM))
                                        .flex_shrink_0()
                                        .into_any_element()
                                }),
                        )
                },
            ));
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(header)
        .child(list.smooth_scroll())
        .into_any_element()
}

pub(super) fn render_working_dir_section(
    ui: &CoreTerminalUiState,
    terminal: &TerminalSettings,
    i18n: &I18nSnapshot,
    theme: &ResolvedTheme,
    motion: &MotionPolicy,
    on_action: &CoreTerminalCallback,
) -> AnyElement {
    let comp = &theme.components;
    let mode = terminal.new_session_working_dir_mode;

    let mode_items = vec![
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeProfileDefault)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeReuseCurrent)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeCustom)),
        SegmentedItem::new(i18n.msg_shared(AppSettingsKey::WorkingDirModeAskEveryTime)),
    ];
    let cb_mode = on_action.clone();
    let mode_segmented = SegmentedControl::new(
        "term-working-dir-mode-segmented",
        mode_items,
        mode.to_index(),
        comp,
    )
    .size(ControlSize::Sm)
    .motion(*motion)
    .on_change(move |idx, window, cx| {
        cb_mode(
            CoreTerminalAction::SetNewSessionWorkingDirMode(NewSessionWorkingDirMode::from_index(
                idx,
            )),
            window,
            cx,
        );
    });

    let mode_desc_key = match mode {
        NewSessionWorkingDirMode::ProfileDefault => {
            AppSettingsKey::WorkingDirModeDescProfileDefault
        }
        NewSessionWorkingDirMode::ReuseCurrent => AppSettingsKey::WorkingDirModeDescReuseCurrent,
        NewSessionWorkingDirMode::Custom => AppSettingsKey::WorkingDirModeDescCustom,
        NewSessionWorkingDirMode::AskEveryTime => AppSettingsKey::WorkingDirModeDescAskEveryTime,
    };

    let mut group = SettingsGroup::new(comp).motion(*motion).child(
        SettingRow::new(
            "term-working-dir-mode-row",
            i18n.msg_shared(AppSettingsKey::WorkingDirModeLabel),
            comp,
        )
        .subtitle(i18n.msg_shared(mode_desc_key))
        .stacked(true)
        .control(mode_segmented)
        .motion(*motion),
    );

    if mode == NewSessionWorkingDirMode::Custom {
        let saved_str = terminal
            .normalized_default_working_dir()
            .map_or_default(|p| p.to_string_lossy().into_owned());
        let has_saved = !saved_str.is_empty();
        let display_state =
            if ui.working_dir_focused || ui.working_dir_dirty || ui.working_dir_error.is_some() {
                ui.working_dir_input.clone()
            } else if has_saved {
                TextEditState::new(saved_str.clone())
            } else {
                TextEditState::default()
            };

        let pending_raw = display_state.text().to_string();
        let pending_trimmed = pending_raw.trim().to_string();
        let can_apply = pending_trimmed != saved_str || ui.working_dir_error.is_some();

        let cb_focus = on_action.clone();
        let cb_select = on_action.clone();
        let cb_clear = on_action.clone();
        let dir_input = TextInput::from_state("term-working-dir-input", &display_state, comp)
            .placeholder(i18n.msg_shared(AppSettingsKey::WorkingDirCustomPlaceholder))
            .focused(ui.working_dir_focused)
            .invalid(ui.working_dir_error.is_some())
            .monospace(true)
            .size(ControlSize::Sm)
            .clear_icon(IconName::Close)
            .clear_tooltip(i18n.msg_shared(AppSettingsKey::TooltipClear))
            .motion(*motion)
            .on_focus(move |window, cx| {
                cb_focus(
                    CoreTerminalAction::SetWorkingDirInputFocus(true),
                    window,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                cb_select(
                    CoreTerminalAction::SetWorkingDirInputSelection { anchor, cursor },
                    window,
                    cx,
                );
            })
            .on_clear(move |window, cx| {
                cb_clear(CoreTerminalAction::ClearWorkingDirInput, window, cx);
            });

        let cb_apply = on_action.clone();
        let apply_btn = Button::new(
            "apply-working-dir-btn",
            i18n.msg_shared(AppSettingsKey::ActionApply),
            comp,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .disabled(!can_apply)
        .motion(*motion)
        .on_click(move |window, cx| {
            let normalized = TerminalSettings::normalize_working_dir(&pending_raw);
            cb_apply(
                CoreTerminalAction::SetDefaultWorkingDir(normalized),
                window,
                cx,
            );
        });

        let cb_browse = on_action.clone();
        let browse_btn = Button::new(
            "browse-working-dir-btn",
            i18n.msg_shared(AppSettingsKey::WorkingDirBrowse),
            comp,
        )
        .variant(ButtonVariant::Secondary)
        .size(ControlSize::Sm)
        .icon(IconName::FolderOpen)
        .motion(*motion)
        .on_click(move |window, cx| {
            cb_browse(CoreTerminalAction::BrowseDefaultWorkingDir, window, cx);
        });

        let mut action_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(ui_rem(6.0))
            .child(browse_btn);

        if has_saved {
            let cb_reset = on_action.clone();
            action_row = action_row.child(
                Button::new(
                    "clear-working-dir-btn",
                    i18n.msg_shared(AppSettingsKey::WorkingDirReset),
                    comp,
                )
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(*motion)
                .on_click(move |window, cx| {
                    cb_reset(CoreTerminalAction::ClearDefaultWorkingDir, window, cx);
                }),
            );
        }

        let mut custom_control = div()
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
                    .child(div().flex_1().min_w(ui_rem(0.0)).child(dir_input))
                    .child(div().flex_shrink_0().child(apply_btn)),
            )
            .child(action_row);

        if let Some(ref err_msg) = ui.working_dir_error {
            let (bg, fg, border) = comp.tone_colors(Tone::Danger);
            custom_control = custom_control.child(
                div()
                    .id("working-dir-error-hint")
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
        } else if let Some(ref status_msg) = ui.working_dir_status {
            let (_, fg, _) = comp.tone_colors(Tone::Success);
            custom_control = custom_control.child(
                div()
                    .id("working-dir-status-hint")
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

        let mut custom_row = SettingRow::new(
            "term-working-dir-custom-row",
            i18n.msg_shared(AppSettingsKey::WorkingDirCustomLabel),
            comp,
        )
        .indent(true)
        .stacked(true)
        .control(custom_control)
        .motion(*motion);
        if has_saved {
            custom_row = custom_row.badge(i18n.msg_shared(CoreKey::CommonCustom));
        }
        group = group.child(custom_row);
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(6.0))
        .child(
            SectionHeader::new(i18n.msg_shared(AppSettingsKey::WorkingDirSection), comp)
                .icon(IconName::FolderOpen),
        )
        .child(group)
        .into_any_element()
}
