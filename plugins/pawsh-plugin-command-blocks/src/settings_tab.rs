//! Preferences tab for `pawsh.command_blocks`: display toggles, one-click OSC 133 shell
//! auto-configuration, per-shell status, and copyable integration scripts.

use crate::PLUGIN_ID;
use crate::shell_config::ProfileIntegrationStatus;
use crate::state::{
    AutoConfigFeedback, AutoConfigFeedbackKind, CommandBlocksMessage, CommandBlocksState, ShellKind,
};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, Elevation, Icon, IconButton,
    SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle, StatusDot, ToggleRow, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{HostActionSink, ICON_SM, IconName, WorkspaceRenderView};
use std::rc::Rc;

fn dispatch_msg(
    sink: &HostActionSink,
    msg: CommandBlocksMessage,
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

fn status_badge_info(
    status: ProfileIntegrationStatus,
    view: &WorkspaceRenderView<'_>,
) -> (String, Tone) {
    match status {
        ProfileIntegrationStatus::Configured => (
            view.t("command_blocks.settings.shell.status.configured")
                .into_owned(),
            Tone::Success,
        ),
        ProfileIntegrationStatus::Outdated => (
            view.t("command_blocks.settings.shell.status.outdated")
                .into_owned(),
            Tone::Warning,
        ),
        ProfileIntegrationStatus::ManualDetected => (
            view.t("command_blocks.settings.shell.status.manual")
                .into_owned(),
            Tone::Accent,
        ),
        ProfileIntegrationStatus::NotConfigured => (
            view.t("command_blocks.settings.shell.status.not_configured")
                .into_owned(),
            Tone::Neutral,
        ),
        ProfileIntegrationStatus::FileMissing => (
            view.t("command_blocks.settings.shell.status.file_missing")
                .into_owned(),
            Tone::Neutral,
        ),
    }
}

fn feedback_message(fb: &AutoConfigFeedback, view: &WorkspaceRenderView<'_>) -> String {
    if let Some((path, err)) = fb.report.first_error() {
        let path_str = path.display().to_string();
        return view.t_args(
            "command_blocks.settings.shell.feedback.error",
            &[("path", &path_str), ("error", err)],
        );
    }

    let changed = fb.report.changed_labels();
    let targets = changed.join(", ");
    if fb.was_remove {
        if fb.report.removed_count() > 0 {
            view.t_args(
                "command_blocks.settings.shell.feedback.removed",
                &[("targets", &targets)],
            )
        } else {
            view.t("command_blocks.settings.shell.feedback.not_installed")
                .into_owned()
        }
    } else if fb.report.installed_count() > 0 {
        view.t_args(
            "command_blocks.settings.shell.feedback.configured",
            &[("targets", &targets)],
        )
    } else if fb.report.updated_count() > 0 {
        view.t_args(
            "command_blocks.settings.shell.feedback.updated",
            &[("targets", &targets)],
        )
    } else if fb.report.skipped_manual_count() > 0 && fb.report.already_configured_count() == 0 {
        view.t("command_blocks.settings.shell.feedback.manual")
            .into_owned()
    } else {
        view.t("command_blocks.settings.shell.feedback.already")
            .into_owned()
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
        view.t("command_blocks.settings.shell.summary_none_detected")
            .into_owned()
    } else {
        let cfg_str = configured_count.to_string();
        let total_str = total_detected.to_string();
        view.t_args(
            "command_blocks.settings.shell.summary_counts",
            &[("configured", &cfg_str), ("total", &total_str)],
        )
    };

    let cta: AnyElement = if all_detected_configured {
        Badge::new(
            view.t("command_blocks.settings.shell.all_configured")
                .into_owned(),
            ct,
        )
        .tone(Tone::Success)
        .icon(IconName::Check)
        .size(ControlSize::Sm)
        .into_any_element()
    } else {
        Button::new(
            "cmd-blocks-auto-all",
            view.t("command_blocks.settings.shell.auto_all")
                .into_owned(),
            ct,
        )
        .variant(ButtonVariant::Subtle)
        .size(ControlSize::Sm)
        .icon(IconName::Zap)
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
                        .min_w(px(180.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(32.0))
                                .h(px(32.0))
                                .flex_shrink_0()
                                .rounded(px(ct.radius_md))
                                .bg(ct.accent_subtle)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(Icon::new(IconName::Sparkles, ICON_SM + 1.0, ct.accent)),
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
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(ct.text)
                                        .whitespace_nowrap()
                                        .truncate()
                                        .child(
                                            view.t("command_blocks.settings.shell.auto_card_title")
                                                .into_owned(),
                                        ),
                                )
                                .child(
                                    div()
                                        .min_w(px(0.0))
                                        .text_size(px(11.0))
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
            div().text_size(px(11.0)).text_color(ct.text_muted).child(
                view.t("command_blocks.settings.shell.auto_card_subtitle")
                    .into_owned(),
            ),
        );

    if let Some(ref fb) = state.last_feedback {
        let (tone, icon) = match fb.kind {
            AutoConfigFeedbackKind::Success => (Tone::Success, IconName::Check),
            AutoConfigFeedbackKind::Info => (Tone::Accent, IconName::Check),
            AutoConfigFeedbackKind::Error => (Tone::Danger, IconName::ShieldAlert),
        };

        let mut banner = Banner::new("cmd-blocks-feedback-banner", feedback_message(fb, view), ct)
            .tone(tone)
            .icon(icon)
            .motion(motion);

        if fb.kind == AutoConfigFeedbackKind::Success && !fb.was_remove && fb.report.any_changed() {
            banner = banner.action(
                view.t("command_blocks.settings.shell.open_new_tab")
                    .into_owned(),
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
    let (selected_badge_label, selected_badge_tone) = status_badge_info(selected_status, view);
    let copied = state.last_copied_shell == Some(selected_shell);
    let copy_label = if copied {
        view.t("command_blocks.settings.shell.copied").into_owned()
    } else {
        view.t("command_blocks.settings.shell.copy").into_owned()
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
                    view.t("command_blocks.settings.shell.auto_configure")
                        .into_owned(),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Sm)
                .icon(IconName::Zap)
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
                    view.t("command_blocks.settings.shell.update").into_owned(),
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
                    view.t("command_blocks.settings.shell.remove").into_owned(),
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
                        view.t("command_blocks.settings.shell.remove").into_owned(),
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
                .text_size(px(11.0))
                .font_family(mono_font.clone())
                .text_color(ct.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(selected_shell.profile_hint()),
        );
    } else {
        for (idx, target) in selected_targets.into_iter().enumerate() {
            let (t_label, t_tone) = status_badge_info(target.status, view);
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
                            .child(StatusDot::from_tone(t_tone, ct).size(6.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(ct.text)
                                    .child(target.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .font_family(mono_font.clone())
                                    .text_size(px(10.5))
                                    .text_color(ct.text_muted)
                                    .whitespace_nowrap()
                                    .truncate()
                                    .child(target.path.display().to_string()),
                            ),
                    )
                    .child(Badge::new(t_label, ct).tone(t_tone).size(ControlSize::Xs)),
            );
        }
    }

    let mut snippet_lines = div().flex().flex_col().gap(px(2.0));
    for line in selected_shell.integration_snippet().lines() {
        snippet_lines = snippet_lines.child(
            div()
                .whitespace_nowrap()
                .child(SharedString::from(line.to_string())),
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
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(ct.text)
                                .child(selected_shell.label()),
                        )
                        .child(
                            Badge::new(selected_badge_label, ct)
                                .tone(selected_badge_tone)
                                .size(ControlSize::Xs),
                        ),
                )
                .child(action_cluster),
        )
        .child(target_rows);

    if selected_status == ProfileIntegrationStatus::ManualDetected {
        snippet_inner = snippet_inner.child(
            Banner::new(
                "cmd-blocks-manual-note",
                view.t("command_blocks.settings.shell.manual_note")
                    .into_owned(),
                ct,
            )
            .tone(Tone::Accent)
            .icon(IconName::Terminal)
            .motion(motion),
        );
    }

    snippet_inner = snippet_inner.child(
        div()
            .id("cmd-blocks-snippet-code")
            .w_full()
            .max_h(px(220.0))
            .p(px(8.0))
            .rounded(px(ct.radius_sm))
            .bg(theme.window_bg)
            .border_1()
            .border_color(ct.border_subtle)
            .overflow_scroll()
            .font_family(mono_font)
            .text_size(px(11.0))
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
                SectionHeader::new(
                    view.t("command_blocks.settings.section.shell").into_owned(),
                    ct,
                )
                .icon(IconName::Command),
            ),
        )
        .child(
            IconButton::new("cmd-blocks-refresh-profiles", IconName::RefreshCw, ct)
                .variant(ButtonVariant::Ghost)
                .box_size(24.0)
                .icon_size(ICON_SM)
                .tooltip(
                    view.t("command_blocks.tooltip.refresh_profiles")
                        .into_owned(),
                )
                .motion(motion)
                .on_click(dispatch_msg(
                    sink,
                    CommandBlocksMessage::RefreshShellProfiles,
                )),
        );

    let child_disabled = !cfg.enabled;

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            SectionHeader::new(
                view.t("command_blocks.settings.section.general")
                    .into_owned(),
                ct,
            )
            .icon(IconName::Terminal),
        )
        .child(
            ToggleRow::new(
                "cmd-blocks-enabled",
                view.t("command_blocks.settings.enabled.title").into_owned(),
                cfg.enabled,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.enabled.subtitle")
                    .into_owned(),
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
                view.t("command_blocks.settings.gutter.title").into_owned(),
                cfg.show_gutter,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.gutter.subtitle")
                    .into_owned(),
            )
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
                view.t("command_blocks.settings.exit_code.title")
                    .into_owned(),
                cfg.show_exit_code,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.exit_code.subtitle")
                    .into_owned(),
            )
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
                view.t("command_blocks.settings.duration.title")
                    .into_owned(),
                cfg.show_duration,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.duration.subtitle")
                    .into_owned(),
            )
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
                view.t("command_blocks.settings.timestamp.title")
                    .into_owned(),
                cfg.show_timestamp,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.timestamp.subtitle")
                    .into_owned(),
            )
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
                view.t("command_blocks.settings.copy_actions.title")
                    .into_owned(),
                cfg.show_copy_actions,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.copy_actions.subtitle")
                    .into_owned(),
            )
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
                view.t("command_blocks.settings.running.title").into_owned(),
                cfg.show_running_indicator,
                ct,
            )
            .subtitle(
                view.t("command_blocks.settings.running.subtitle")
                    .into_owned(),
            )
            .disabled(child_disabled)
            .motion(motion)
            .on_toggle(dispatch_msg(
                sink,
                CommandBlocksMessage::SetShowRunningIndicator(!cfg.show_running_indicator),
            )),
        )
        .child(Divider::horizontal(ct))
        .child(shell_header_row)
        .child(render_auto_configure_card(state, view, sink))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(ct.text_muted)
                .child(view.t("command_blocks.settings.shell.hint").into_owned()),
        )
        .child(div().w_full().min_w(px(0.0)).child(shell_selector))
        .child(snippet_box)
        .child(Divider::horizontal(ct))
        .child(
            div().w_full().flex().justify_end().child(
                Button::new(
                    "cmd-blocks-reset",
                    view.t("command_blocks.settings.reset").into_owned(),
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
