//! Preferences tab for `pawsh.command_blocks`: display toggles, one-click OSC 133 shell
//! auto-configuration, per-shell status, and copyable integration scripts.

use crate::PLUGIN_ID;
use crate::i18n::CommandBlocksKey;
use crate::shell_config::ProfileIntegrationStatus;
use crate::state::{
    AutoConfigFeedback, AutoConfigFeedbackKind, CommandBlocksMessage, CommandBlocksState, ShellKind,
};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Banner, Button, ButtonVariant, Card, ControlSize, Divider, Elevation, Icon, IconButton,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, SettingsGroup, ToggleRow,
    Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, ICON_SM, IconName, WorkspaceRenderView};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: CommandBlocksMessage,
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

fn status_badge_info(
    status: ProfileIntegrationStatus,
    view: &WorkspaceRenderView<'_>,
) -> (SharedString, Tone) {
    match status {
        ProfileIntegrationStatus::Configured => (
            view.msg(CommandBlocksKey::SettingsShellStatusConfigured),
            Tone::Success,
        ),
        ProfileIntegrationStatus::Outdated => (
            view.msg(CommandBlocksKey::SettingsShellStatusOutdated),
            Tone::Warning,
        ),
        ProfileIntegrationStatus::ManualDetected => (
            view.msg(CommandBlocksKey::SettingsShellStatusManual),
            Tone::Accent,
        ),
        ProfileIntegrationStatus::NotConfigured => (
            view.msg(CommandBlocksKey::SettingsShellStatusNotConfigured),
            Tone::Neutral,
        ),
        ProfileIntegrationStatus::FileMissing => (
            view.msg(CommandBlocksKey::SettingsShellStatusFileMissing),
            Tone::Neutral,
        ),
    }
}

fn feedback_message(fb: &AutoConfigFeedback, view: &WorkspaceRenderView<'_>) -> SharedString {
    if let Some((path, err)) = fb.report.first_error() {
        let path_str = path.display().to_string();
        return view.fmt(CommandBlocksKey::settings_shell_feedback_error(
            &path_str, err,
        ));
    }

    let changed = fb.report.changed_labels();
    let targets = changed.join(", ");
    if fb.was_remove {
        if fb.report.removed_count() > 0 {
            view.fmt(CommandBlocksKey::settings_shell_feedback_removed(&targets))
        } else {
            view.msg(CommandBlocksKey::SettingsShellFeedbackNotInstalled)
        }
    } else if fb.report.installed_count() > 0 {
        view.fmt(CommandBlocksKey::settings_shell_feedback_configured(
            &targets,
        ))
    } else if fb.report.updated_count() > 0 {
        view.fmt(CommandBlocksKey::settings_shell_feedback_updated(&targets))
    } else if fb.report.skipped_manual_count() > 0 && fb.report.already_configured_count() == 0 {
        view.msg(CommandBlocksKey::SettingsShellFeedbackManual)
    } else {
        view.msg(CommandBlocksKey::SettingsShellFeedbackAlready)
    }
}

fn render_auto_configure_card(
    state: &CommandBlocksState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let (configured_count, total_detected) = state.detected_summary();
    let all_detected_configured = total_detected > 0 && configured_count == total_detected;

    let summary_text = if total_detected == 0 {
        view.msg(CommandBlocksKey::SettingsShellSummaryNoneDetected)
    } else {
        view.fmt(CommandBlocksKey::settings_shell_summary_counts(
            configured_count,
            total_detected,
        ))
    };

    let cta: AnyElement = if all_detected_configured {
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(5.0))
            .text_size(ui_rem(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(ct.success)
            .child(Icon::new(IconName::Check, 13.0, ct.success))
            .child(view.msg(CommandBlocksKey::SettingsShellAllConfigured))
            .into_any_element()
    } else {
        Button::new(
            "cmd-blocks-auto-all",
            view.msg(CommandBlocksKey::SettingsShellAutoAll),
            ct,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .icon(IconName::Terminal)
        .motion(motion)
        .on_click(dispatch_msg(
            sink,
            CommandBlocksMessage::AutoConfigureAllDetected,
        ))
        .into_any_element()
    };

    let mut inner = div()
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(180.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(ui_rem(32.0))
                                .h(ui_rem(32.0))
                                .flex_shrink_0()
                                .rounded(px(ct.radius_md))
                                .bg(ct.accent_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::Terminal, ICON_SM + 1.0, ct.accent)),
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
                                        .text_size(ui_rem(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ct.text)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(
                                            view.msg(CommandBlocksKey::SettingsShellAutoCardTitle),
                                        ),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .text_size(ui_rem(11.0))
                                        .text_color(ct.text_muted)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(summary_text),
                                ),
                        ),
                )
                .child(cta),
        )
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(CommandBlocksKey::SettingsShellAutoCardSubtitle)),
        );

    if let Some(ref fb) = state.last_feedback {
        let (tone, icon) = match fb.kind {
            AutoConfigFeedbackKind::Success => (Tone::Success, IconName::Check),
            AutoConfigFeedbackKind::Info => (Tone::Accent, IconName::Info),
            AutoConfigFeedbackKind::Error => (Tone::Danger, IconName::AlertCircle),
        };

        let mut banner = Banner::new("cmd-blocks-feedback-banner", feedback_message(fb, view), ct)
            .tone(tone)
            .icon(icon)
            .motion(motion);

        if fb.kind == AutoConfigFeedbackKind::Success && !fb.was_remove && fb.report.any_changed() {
            banner = banner.action(
                view.msg(CommandBlocksKey::SettingsShellOpenNewTab),
                dispatch_msg(sink, CommandBlocksMessage::OpenNewLocalTab),
            );
        }

        inner = inner.child(banner);
    }

    Card::new(ct)
        .padding(12.0)
        .elevation(Elevation::Control)
        .motion(motion)
        .child(inner)
        .into_any_element()
}

/// Renders the `Command Blocks` Preferences tab.
pub fn render_settings_tab(
    state: &CommandBlocksState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();
    let cfg = &state.config;
    let selected_shell = state.selected_shell;

    let active_shell_idx = ShellKind::ALL
        .iter()
        .position(|&s| s == selected_shell)
        .unwrap_or(0);
    let shell_items = ShellKind::ALL
        .iter()
        .map(|&shell| {
            let status = state.aggregate_shell_status(shell);
            let (status_label, _) = status_badge_info(status, view);
            let mut item = SegmentedItem::new(shell.label()).tooltip(status_label);
            match status {
                ProfileIntegrationStatus::Configured | ProfileIntegrationStatus::ManualDetected => {
                    item = item.icon(IconName::Check);
                }
                ProfileIntegrationStatus::Outdated => {
                    item = item.icon(IconName::RefreshCw);
                }
                ProfileIntegrationStatus::NotConfigured | ProfileIntegrationStatus::FileMissing => {
                }
            }
            item
        })
        .collect();
    let shell_sink = Rc::clone(sink);
    let shell_selector =
        SegmentedControl::new("cmd-blocks-shell-seg", shell_items, active_shell_idx, ct)
            .size(ControlSize::Sm)
            .pill_style(SegmentedPillStyle::Elevated)
            .motion(motion)
            .on_change(move |idx, window, cx| {
                if let Some(&shell) = ShellKind::ALL.get(idx) {
                    shell_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            CommandBlocksMessage::SelectShell(shell),
                        ),
                        window,
                        cx,
                    );
                }
            });

    let selected_targets = state.targets_for_shell(selected_shell);
    let any_removable = selected_targets.iter().any(|t| t.status.can_remove());
    let selected_status = state.aggregate_shell_status(selected_shell);
    let copied = state.last_copied_shell == Some(selected_shell);
    let copy_label = if copied {
        view.msg(CommandBlocksKey::SettingsShellCopied)
    } else {
        view.msg(CommandBlocksKey::SettingsShellCopy)
    };
    let copy_is_primary = selected_status == ProfileIntegrationStatus::ManualDetected;

    let mut action_cluster = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(6.0));
    match selected_status {
        ProfileIntegrationStatus::NotConfigured | ProfileIntegrationStatus::FileMissing => {
            action_cluster = action_cluster.child(
                Button::new(
                    "cmd-blocks-auto-shell",
                    view.msg(CommandBlocksKey::SettingsShellAutoConfigure),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(IconName::Terminal)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    CommandBlocksMessage::AutoConfigureShell(selected_shell),
                )),
            );
        }
        ProfileIntegrationStatus::Outdated => {
            action_cluster = action_cluster.child(
                Button::new(
                    "cmd-blocks-update-shell",
                    view.msg(CommandBlocksKey::SettingsShellUpdate),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(IconName::RefreshCw)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    CommandBlocksMessage::AutoConfigureShell(selected_shell),
                )),
            );
        }
        ProfileIntegrationStatus::Configured => {
            action_cluster = action_cluster.child(
                Button::new(
                    "cmd-blocks-remove-shell",
                    view.msg(CommandBlocksKey::SettingsShellRemove),
                    ct,
                )
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    CommandBlocksMessage::RemoveShellIntegration(selected_shell),
                )),
            );
        }
        ProfileIntegrationStatus::ManualDetected => {
            if any_removable {
                action_cluster = action_cluster.child(
                    Button::new(
                        "cmd-blocks-remove-shell",
                        view.msg(CommandBlocksKey::SettingsShellRemove),
                        ct,
                    )
                    .variant(ButtonVariant::DangerOutline)
                    .size(ControlSize::Sm)
                    .icon(IconName::Trash)
                    .motion(motion)
                    .on_click(dispatch_msg(
                        sink,
                        CommandBlocksMessage::RemoveShellIntegration(selected_shell),
                    )),
                );
            }
        }
    }

    action_cluster = action_cluster.child(
        Button::new("cmd-blocks-copy-snippet", copy_label, ct)
            .variant(if copied {
                ButtonVariant::Primary
            } else if copy_is_primary {
                ButtonVariant::Subtle
            } else {
                ButtonVariant::Secondary
            })
            .size(ControlSize::Sm)
            .icon(if copied {
                IconName::Check
            } else {
                IconName::Copy
            })
            .motion(motion)
            .on_click(dispatch_msg(
                sink,
                CommandBlocksMessage::CopyShellSnippet(selected_shell),
            )),
    );

    let mono_font = SharedString::from(view.terminal_settings.font_family.clone());
    let mut target_rows = div().w_full().flex().flex_col().gap(px(4.0));
    if selected_targets.is_empty() {
        target_rows = target_rows.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .px(px(8.0))
                .py(px(5.0))
                .rounded(px(ct.radius_sm))
                .bg(theme.window_bg)
                .border_1()
                .border_color(ct.border_subtle)
                .text_size(ui_rem(11.0))
                .font_family(mono_font.clone())
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(selected_shell.profile_hint()),
        );
    } else {
        for (idx, target) in selected_targets.into_iter().enumerate() {
            let (t_label, t_tone) = status_badge_info(target.status, view);
            let t_color = match t_tone {
                Tone::Success => ct.success,
                Tone::Warning => ct.warning,
                Tone::Accent => ct.accent,
                Tone::Danger => ct.danger,
                Tone::Neutral => ct.text_muted,
            };
            target_rows = target_rows.child(
                div()
                    .id(SharedString::from(format!(
                        "cmd-blocks-target-{}-{idx}",
                        selected_shell.id()
                    )))
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(ct.radius_sm))
                    .bg(theme.window_bg)
                    .border_1()
                    .border_color(ct.border_subtle)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(ui_rem(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ct.text)
                                    .child(target.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .font_family(mono_font.clone())
                                    .text_size(ui_rem(10.5))
                                    .text_color(ct.text_muted)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(target.path.display().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(ui_rem(10.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t_color)
                            .child(t_label),
                    ),
            );
        }
    }

    let mut snippet_lines = div().flex().flex_col().gap(px(2.0));
    for line in selected_shell.integration_snippet().lines() {
        snippet_lines = snippet_lines.child(
            div()
                .whitespace_nowrap()
                .child(SharedString::new_static(line)),
        );
    }

    let mut snippet_inner = div()
        .w_full()
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(ui_rem(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(selected_shell.label()),
                        ),
                )
                .child(action_cluster),
        )
        .child(target_rows);

    if selected_status == ProfileIntegrationStatus::ManualDetected {
        snippet_inner = snippet_inner.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(CommandBlocksKey::SettingsShellManualNote)),
        );
    }

    snippet_inner = snippet_inner.child(
        div()
            .id("cmd-blocks-snippet-code")
            .w_full()
            .max_h(ui_rem(220.0))
            .p(px(8.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.window_bg)
            .border_1()
            .border_color(ct.border_subtle)
            .overflow_scroll()
            .font_family(mono_font)
            .text_size(ui_rem(11.0))
            .text_color(ct.text)
            .child(snippet_lines)
            .smooth_scroll(),
    );

    let snippet_box = Card::new(ct)
        .padding(10.0)
        .motion(motion)
        .child(snippet_inner);

    let shell_header_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div().flex_1().min_w(px(0.0)).child(
                SectionHeader::new(view.msg(CommandBlocksKey::SettingsSectionShell), ct)
                    .icon(IconName::Terminal),
            ),
        )
        .child(
            IconButton::new("cmd-blocks-refresh-profiles", IconName::RefreshCw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(24.0)
                .icon_size(ICON_SM)
                .tooltip(view.msg(CommandBlocksKey::TooltipRefreshProfiles))
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    CommandBlocksMessage::RefreshShellProfiles,
                )),
        );

    let child_disabled = !cfg.enabled;
    let auto_inject_active = view.terminal_settings.shell_integration.is_auto();

    let mut root = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            SectionHeader::new(view.msg(CommandBlocksKey::SettingsSectionGeneral), ct)
                .icon(IconName::SquareTerminal),
        )
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    ToggleRow::new(
                        "cmd-blocks-enabled",
                        view.msg(CommandBlocksKey::SettingsEnabledTitle),
                        cfg.enabled,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetEnabled(!cfg.enabled),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "cmd-blocks-gutter",
                        view.msg(CommandBlocksKey::SettingsGutterTitle),
                        cfg.show_gutter,
                        ct,
                    )
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetShowGutter(!cfg.show_gutter),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "cmd-blocks-exit-code",
                        view.msg(CommandBlocksKey::SettingsExitCodeTitle),
                        cfg.show_exit_code,
                        ct,
                    )
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetShowExitCode(!cfg.show_exit_code),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "cmd-blocks-duration",
                        view.msg(CommandBlocksKey::SettingsDurationTitle),
                        cfg.show_duration,
                        ct,
                    )
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetShowDuration(!cfg.show_duration),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "cmd-blocks-timestamp",
                        view.msg(CommandBlocksKey::SettingsTimestampTitle),
                        cfg.show_timestamp,
                        ct,
                    )
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetShowTimestamp(!cfg.show_timestamp),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "cmd-blocks-copy-actions",
                        view.msg(CommandBlocksKey::SettingsCopyActionsTitle),
                        cfg.show_copy_actions,
                        ct,
                    )
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetShowCopyActions(!cfg.show_copy_actions),
                    )),
                )
                .child(
                    ToggleRow::new(
                        "cmd-blocks-running",
                        view.msg(CommandBlocksKey::SettingsRunningTitle),
                        cfg.show_running_indicator,
                        ct,
                    )
                    .indent(true)
                    .disabled(child_disabled)
                    .motion(motion)
                    .on_toggle(dispatch_msg(
                        sink,
                        CommandBlocksMessage::SetShowRunningIndicator(!cfg.show_running_indicator),
                    )),
                ),
        )
        .child(Divider::horizontal(ct))
        .child(shell_header_row);

    if auto_inject_active {
        root = root.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(CommandBlocksKey::SettingsShellAutoInjectActiveNote)),
        );
    }

    root.child(render_auto_configure_card(state, view, sink))
        .child(div().w_full().min_w(px(0.0)).child(shell_selector))
        .child(snippet_box)
        .child(Divider::horizontal(ct))
        .child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    "cmd-blocks-reset",
                    view.msg(CommandBlocksKey::SettingsReset),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .icon(IconName::RotateCcw)
                .motion(motion)
                .on_click(dispatch_msg(sink, CommandBlocksMessage::ResetDefaults)),
            ),
        )
        .into_any_element()
}
