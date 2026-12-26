//! Modular bridge embedding the shared collapsible Appearance Overrides editor and
//! Live Preview mini terminal card inside the SSH Host Editor modal (`P2.3`).

use crate::state::{
    HostDraftField, HostEditorDraft, HostEnvironmentChoice, SshInputFocus, SshUiMessage, SshUiState,
};
use crate::ui_plugin::ACTIONS;
use gpui_kit::{AnyElement, PathPromptOptions, SharedString};
use pawsh_core::EnvironmentVisualStyle;
use pawsh_ssh::{EnvironmentPreset, SshEnvironmentTag};
use pawsh_ui::{
    AppearanceDraftField, AppearanceEditorAction, AppearanceEditorCallback, AppearanceEditorProps,
    HostActionSink, WorkspaceRenderView, render_appearance_editor_section,
};
use std::rc::Rc;

/// Resolves a preview [`EnvironmentVisualStyle`] reflecting the draft's selected environment tag
/// so the SSH Host Editor's Live Preview shows matching border/tint feedback immediately.
pub fn preview_env_style_for_draft(draft: &HostEditorDraft) -> Option<EnvironmentVisualStyle> {
    let preset = match draft.env_choice {
        HostEnvironmentChoice::None => return None,
        HostEnvironmentChoice::Production => EnvironmentPreset::Production,
        HostEnvironmentChoice::Staging => EnvironmentPreset::Staging,
        HostEnvironmentChoice::Development => EnvironmentPreset::Development,
        HostEnvironmentChoice::Testing => EnvironmentPreset::Testing,
        HostEnvironmentChoice::Sandbox => EnvironmentPreset::Sandbox,
        HostEnvironmentChoice::Custom => {
            let lbl = draft.env_custom_label.trim();
            EnvironmentPreset::Custom(if lbl.is_empty() {
                "CUSTOM".to_string()
            } else {
                lbl.to_string()
            })
        }
    };
    let mut tag = SshEnvironmentTag::from_preset(preset);
    let custom_color = draft.env_custom_color.trim();
    if !custom_color.is_empty() {
        tag.top_bar_color = Some(custom_color.to_string());
        tag.border_accent_color = Some(custom_color.to_string());
    }
    let wm = draft.env_watermark.trim();
    if !wm.is_empty() {
        tag.watermark_text = Some(wm.to_string());
    }
    Some(tag.to_visual_style())
}

/// Renders the collapsible Appearance section with Live Preview for the SSH Host Editor.
pub fn render_ssh_host_appearance_section(
    ui_state: &SshUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let draft = &ui_state.host_draft;
    let focused_field = match ui_state.focused_input {
        Some(SshInputFocus::HostDraft(HostDraftField::AppearanceFontFamily)) => {
            Some(AppearanceDraftField::FontFamily)
        }
        Some(SshInputFocus::HostDraft(HostDraftField::AppearanceBackgroundImage)) => {
            Some(AppearanceDraftField::BackgroundImage)
        }
        _ => None,
    };

    let sample_title = {
        let user = draft.username.trim();
        let host = draft.hostname.trim();
        if !user.is_empty() && !host.is_empty() {
            format!("{user}@{host}")
        } else if !draft.name.trim().is_empty() {
            draft.name.trim().to_string()
        } else {
            "user@ssh-host".to_string()
        }
    };
    let preview_env = preview_env_style_for_draft(draft);
    let global_terminal_snapshot = view.terminal_settings.clone();
    let locale = view.i18n.locale();
    let sink_cb = Rc::clone(sink);

    let on_action: AppearanceEditorCallback = Rc::new(move |action, window, cx| {
        if matches!(action, AppearanceEditorAction::BrowseBackgroundImage) {
            let prompt = SharedString::new_static(match locale {
                pawsh_core::Locale::ZhCn => "选择终端背景图片",
                pawsh_core::Locale::En => "Choose Terminal Background Image",
            });
            let rx = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some(prompt),
            });
            let win_handle = window.window_handle();
            let sink_async = Rc::clone(&sink_cb);
            cx.spawn(async move |cx| {
                if let Ok(Ok(Some(paths))) = rx.await
                    && let Some(path) = paths.into_iter().next()
                {
                    let chosen = path.to_string_lossy().into_owned();
                    let _ = win_handle.update(cx, |_, window, cx| {
                        sink_async(
                            ACTIONS.message(SshUiMessage::SetHostDraftBackgroundImage(chosen)),
                            window,
                            cx,
                        );
                        window.activate_window();
                    });
                }
            })
            .detach();
            return;
        }
        sink_cb(
            ACTIONS.message(SshUiMessage::AppearanceAction {
                action,
                global_terminal: Box::new(global_terminal_snapshot.clone()),
            }),
            window,
            cx,
        );
    });

    let props = AppearanceEditorProps {
        id_prefix: "ssh-host",
        draft: &draft.appearance,
        focused_field,
        global_theme: view.theme.as_ref(),
        global_terminal: view.terminal_settings,
        services: view.services,
        env_style: preview_env.as_ref(),
        sample_title: &sample_title,
        locale,
        motion: view.effective_motion(),
    };
    render_appearance_editor_section(&props, &on_action)
}
