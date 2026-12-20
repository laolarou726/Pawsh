//! Preferences tab for `pawsh.command_blocks`: display toggles and copyable OSC 133 shell
//! integration scripts for Bash, Zsh, Fish, and PowerShell.

use crate::PLUGIN_ID;
use crate::state::{CommandBlocksMessage, CommandBlocksState, ShellKind};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::{
    HostActionSink, IconName, WorkspaceRenderView, icon_action_button, quiet_chip, section_divider,
    section_header, toggle_row,
};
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

/// Renders the `Command Blocks` Preferences tab.
pub fn render_settings_tab(
    state: &CommandBlocksState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let cfg = &state.config;
    let selected_shell = state.selected_shell;

    let mut shell_chips = div().flex().items_center().flex_wrap().gap(px(5.0));
    for shell in ShellKind::ALL {
        let active = shell == selected_shell;
        shell_chips = shell_chips.child(quiet_chip(
            format!("cmd-blocks-shell-{}", shell.id()),
            shell.label(),
            active,
            false,
            theme,
            dispatch_msg(sink, CommandBlocksMessage::SelectShell(shell)),
        ));
    }

    let copy_label = if state.last_copied_shell == Some(selected_shell) {
        view.t("command_blocks.settings.shell.copied").into_owned()
    } else {
        view.t("command_blocks.settings.shell.copy").into_owned()
    };

    let mono_font = SharedString::from(view.terminal_settings.font_family.clone());
    let mut snippet_lines = div().flex().flex_col().gap(px(2.0));
    for line in selected_shell.integration_snippet().lines() {
        snippet_lines = snippet_lines.child(
            div()
                .whitespace_nowrap()
                .child(SharedString::from(line.to_string())),
        );
    }

    let snippet_box = div()
        .w_full()
        .p(px(10.0))
        .rounded(px(8.0))
        .bg(theme.control_bg)
        .border_1()
        .border_color(theme.subtle_border)
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(SharedString::from(format!(
                            "{} · {}",
                            selected_shell.label(),
                            selected_shell.profile_hint()
                        ))),
                )
                .child(div().flex_shrink_0().child(icon_action_button(
                    "cmd-blocks-copy-snippet",
                    if state.last_copied_shell == Some(selected_shell) {
                        IconName::Check
                    } else {
                        IconName::Copy
                    },
                    copy_label,
                    true,
                    theme,
                    dispatch_msg(sink, CommandBlocksMessage::CopyShellSnippet(selected_shell)),
                ))),
        )
        .child(
            div()
                .id("cmd-blocks-snippet-code")
                .w_full()
                .p(px(8.0))
                .rounded(px(6.0))
                .bg(theme.window_bg)
                .overflow_x_scroll()
                .font_family(mono_font)
                .text_size(px(11.0))
                .text_color(theme.text)
                .child(snippet_lines),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(section_header(
            view.t("command_blocks.settings.section.general")
                .into_owned(),
            None,
            theme,
        ))
        .child(toggle_row(
            "cmd-blocks-enabled",
            view.t("command_blocks.settings.enabled.title").into_owned(),
            view.t("command_blocks.settings.enabled.subtitle")
                .into_owned(),
            cfg.enabled,
            theme,
            dispatch_msg(sink, CommandBlocksMessage::SetEnabled(!cfg.enabled)),
        ))
        .child(toggle_row(
            "cmd-blocks-gutter",
            view.t("command_blocks.settings.gutter.title").into_owned(),
            view.t("command_blocks.settings.gutter.subtitle")
                .into_owned(),
            cfg.show_gutter,
            theme,
            dispatch_msg(sink, CommandBlocksMessage::SetShowGutter(!cfg.show_gutter)),
        ))
        .child(toggle_row(
            "cmd-blocks-exit-code",
            view.t("command_blocks.settings.exit_code.title")
                .into_owned(),
            view.t("command_blocks.settings.exit_code.subtitle")
                .into_owned(),
            cfg.show_exit_code,
            theme,
            dispatch_msg(
                sink,
                CommandBlocksMessage::SetShowExitCode(!cfg.show_exit_code),
            ),
        ))
        .child(toggle_row(
            "cmd-blocks-duration",
            view.t("command_blocks.settings.duration.title")
                .into_owned(),
            view.t("command_blocks.settings.duration.subtitle")
                .into_owned(),
            cfg.show_duration,
            theme,
            dispatch_msg(
                sink,
                CommandBlocksMessage::SetShowDuration(!cfg.show_duration),
            ),
        ))
        .child(toggle_row(
            "cmd-blocks-timestamp",
            view.t("command_blocks.settings.timestamp.title")
                .into_owned(),
            view.t("command_blocks.settings.timestamp.subtitle")
                .into_owned(),
            cfg.show_timestamp,
            theme,
            dispatch_msg(
                sink,
                CommandBlocksMessage::SetShowTimestamp(!cfg.show_timestamp),
            ),
        ))
        .child(toggle_row(
            "cmd-blocks-copy-actions",
            view.t("command_blocks.settings.copy_actions.title")
                .into_owned(),
            view.t("command_blocks.settings.copy_actions.subtitle")
                .into_owned(),
            cfg.show_copy_actions,
            theme,
            dispatch_msg(
                sink,
                CommandBlocksMessage::SetShowCopyActions(!cfg.show_copy_actions),
            ),
        ))
        .child(toggle_row(
            "cmd-blocks-running",
            view.t("command_blocks.settings.running.title").into_owned(),
            view.t("command_blocks.settings.running.subtitle")
                .into_owned(),
            cfg.show_running_indicator,
            theme,
            dispatch_msg(
                sink,
                CommandBlocksMessage::SetShowRunningIndicator(!cfg.show_running_indicator),
            ),
        ))
        .child(section_divider(theme))
        .child(section_header(
            view.t("command_blocks.settings.section.shell").into_owned(),
            None,
            theme,
        ))
        .child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("command_blocks.settings.shell.hint").into_owned()),
        )
        .child(shell_chips)
        .child(snippet_box)
        .child(section_divider(theme))
        .child(
            div()
                .w_full()
                .flex()
                .justify_end()
                .child(icon_action_button(
                    "cmd-blocks-reset",
                    IconName::RotateCcw,
                    view.t("command_blocks.settings.reset").into_owned(),
                    false,
                    theme,
                    dispatch_msg(sink, CommandBlocksMessage::ResetDefaults),
                )),
        )
        .into_any_element()
}
