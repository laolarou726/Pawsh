//! Floating Z5 modal overlays for `pawsh.snippets`:
//! 1. Quick Run fuzzy snippet picker (`OVERLAY_QUICK_RUN`)
//! 2. Interactive Parameter Prompt modal (`OVERLAY_PARAM_PROMPT`)
//! 3. Add / Edit Command Snippet modal (`OVERLAY_EDITOR`)

use crate::model::{ExecutionMode, OsHint, ShellHint};
use crate::search::{SnippetFilter, search_snippets};
use crate::state::{
    EditorField, LaunchSnippetRequest, ParamPromptState, SnippetEditorState, SnippetsMessage,
    SnippetsRuntime, collect_broadcast_session_ids,
};
use crate::template::extract_interactive_vars;
use crate::{ICON_SNIPPETS_ASSET_PATH, PLUGIN_ID};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, ControlSize, Divider, EmptyState, ListRow,
    Modal, SearchInput, SectionHeader, SegmentedControl, SegmentedItem, SegmentedPillStyle,
    SettingRow, SettingsGroup, TextInput, ToggleRow, Tone,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

#[inline]
const fn platform_mono_font() -> &'static str {
    #[cfg(target_os = "macos")]
    {
        "Menlo"
    }
    #[cfg(target_os = "windows")]
    {
        "Consolas"
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "monospace"
    }
}

fn dispatch(
    sink: &HostActionSink,
    msg: SnippetsMessage,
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

/// Renders the Quick Run fuzzy snippet picker modal (`OVERLAY_QUICK_RUN`).
pub fn render_quick_run_modal(
    state: &SnippetsRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let filter = SnippetFilter {
        query: state.quick_run_query.text().to_string(),
        ..SnippetFilter::default()
    };
    let results = search_snippets(&state.config.snippets, &filter);
    let broadcast_targets = collect_broadcast_session_ids(view);
    let active_sid = view.active_session.map(|s| s.id);
    let active_target = view.active_session.map(|s| s.target.clone());
    let active_title = view.active_session.map(|s| s.title.clone());
    let active_cwd = view
        .active_cursor
        .and_then(|c| c.cwd.as_deref())
        .map(ToString::to_string);

    let sel_sink = Rc::clone(sink);
    let search = SearchInput::new(
        "snippets-quick-run-input",
        state.quick_run_query.text().to_string(),
        IconName::Search,
        ct,
    )
    .selection(
        state.quick_run_query.selection_anchor(),
        state.quick_run_query.cursor(),
    )
    .placeholder(view.t("snippets.quick_run.placeholder").into_owned())
    .clear_icon(IconName::Close)
    .focused(true)
    .motion(motion)
    .on_focus(dispatch(sink, SnippetsMessage::FocusQuickRunSearch))
    .on_selection_change(move |anchor, cursor, window, cx| {
        sel_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetQuickRunSelection { anchor, cursor },
            ),
            window,
            cx,
        );
    })
    .on_clear(dispatch(sink, SnippetsMessage::ClearQuickRunQuery));

    let mode_sink = Rc::clone(sink);
    let mode_selector = SegmentedControl::new(
        "snippets-quick-run-mode",
        ExecutionMode::ALL
            .iter()
            .map(|m| SegmentedItem::new(view.t(m.i18n_key()).into_owned()))
            .collect(),
        state.quick_run_mode.index(),
        ct,
    )
    .pill_style(SegmentedPillStyle::Accent)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        mode_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetQuickRunMode(ExecutionMode::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let mut list = div()
        .id("snippets-quick-run-list")
        .w_full()
        .max_h(px(340.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(4.0));

    if results.is_empty() {
        list = list.child(
            EmptyState::new(view.t("snippets.quick_run.empty").into_owned(), ct)
                .icon(ICON_SNIPPETS_ASSET_PATH)
                .motion(motion),
        );
    } else {
        for (idx, scored) in results.iter().enumerate() {
            let s = &scored.snippet;
            let selected = idx == state.quick_run_selected;
            let vars_count = extract_interactive_vars(&s.command, &s.param_defaults).len();
            let subtitle = match &s.folder {
                Some(folder) => format!("{folder} · {}", s.command),
                None => s.command.clone(),
            };
            let mut row = ListRow::new(
                SharedString::from(format!("snippets-qr-row-{idx}")),
                s.title.clone(),
                ct,
            )
            .subtitle(subtitle)
            .icon(if s.favorite {
                IconName::Star
            } else {
                IconName::Terminal
            })
            .selected(selected)
            .motion(motion)
            .on_click(dispatch(
                sink,
                SnippetsMessage::LaunchSnippet(Box::new(LaunchSnippetRequest {
                    snippet_id: s.id.clone(),
                    mode: state.quick_run_mode,
                    active_session: active_sid,
                    target: active_target.clone(),
                    session_title: active_title.clone(),
                    cwd: active_cwd.clone(),
                    broadcast_targets: broadcast_targets.clone(),
                })),
            ));

            if vars_count > 0 {
                let vc = vars_count.to_string();
                row = row.trailing(
                    Badge::new(
                        view.t_args("snippets.quick_run.vars_badge", &[("count", &vc)]),
                        ct,
                    )
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
                );
            }
            list = list.child(row);
        }
    }

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 560.0)
    } else {
        560.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(280.0, 620.0)
    } else {
        620.0
    };

    Modal::new("snippets-quick-run-modal", ct)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.t("snippets.quick_run.title").into_owned())
        .subtitle(view.t("snippets.quick_run.subtitle").into_owned())
        .icon(ICON_SNIPPETS_ASSET_PATH)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("snippets.action.close").into_owned())
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CloseQuickRun))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(search)
                .child(mode_selector)
                .child(Divider::horizontal(ct))
                .child(list.smooth_scroll()),
        )
        .into_any_element()
}

/// Renders the bilingual Interactive Variable Prompt modal (`OVERLAY_PARAM_PROMPT`).
pub fn render_param_prompt_modal(
    prompt: &ParamPromptState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut fields = div().w_full().flex().flex_col().gap(px(10.0));
    for (idx, (spec, edit)) in prompt.vars.iter().zip(prompt.inputs.iter()).enumerate() {
        let sel_sink = Rc::clone(sink);
        let placeholder = view.t_args("snippets.prompt.placeholder", &[("name", &spec.name)]);
        let focused = idx == prompt.focused_index;

        fields = fields.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(ct.text)
                                .child(spec.display_label().to_string()),
                        )
                        .child(
                            Badge::new(format!("{{{{{}}}}}", spec.name), ct)
                                .tone(Tone::Neutral)
                                .size(ControlSize::Xs),
                        ),
                )
                .child(
                    TextInput::new(
                        SharedString::from(format!("snippets-param-input-{idx}")),
                        edit.text().to_string(),
                        ct,
                    )
                    .selection(edit.selection_anchor(), edit.cursor())
                    .placeholder(placeholder)
                    .focused(focused)
                    .motion(motion)
                    .on_focus(dispatch(sink, SnippetsMessage::FocusParamIndex(idx)))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sel_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SnippetsMessage::SetParamSelection {
                                    index: idx,
                                    anchor,
                                    cursor,
                                },
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        );
    }

    let preview_box = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(SectionHeader::new(
            view.t("snippets.prompt.preview").into_owned(),
            ct,
        ))
        .child(
            div()
                .w_full()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(6.0))
                .bg(ct.elevated)
                .border_1()
                .border_color(ct.border_subtle)
                .font_family(platform_mono_font())
                .text_size(px(12.0))
                .text_color(ct.text)
                .child(prompt.rendered_preview()),
        );

    let mode_sink = Rc::clone(sink);
    let mode_selector = SegmentedControl::new(
        "snippets-param-mode",
        ExecutionMode::ALL
            .iter()
            .map(|m| SegmentedItem::new(view.t(m.i18n_key()).into_owned()))
            .collect(),
        prompt.mode.index(),
        ct,
    )
    .pill_style(SegmentedPillStyle::Accent)
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        mode_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetParamMode(ExecutionMode::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let remember_chk = Checkbox::new(
        "snippets-param-remember",
        prompt.save_defaults,
        IconName::Check,
        ct,
    )
    .label(view.t("snippets.prompt.remember_defaults").into_owned())
    .motion(motion)
    .on_toggle(dispatch(sink, SnippetsMessage::ToggleParamSaveDefaults));

    let confirm_label = view.t(prompt.mode.i18n_key()).into_owned();
    let footer = div()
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
                .text_color(theme.text_muted)
                .whitespace_nowrap()
                .truncate()
                .child(view.t("snippets.prompt.hint_keys").into_owned()),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "snippets-param-cancel",
                        view.t("snippets.action.cancel").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Secondary)
                    .motion(motion)
                    .on_click(dispatch(sink, SnippetsMessage::CancelParamPrompt)),
                )
                .child(
                    Button::new("snippets-param-confirm", confirm_label, ct)
                        .variant(ButtonVariant::Primary)
                        .icon(IconName::Check)
                        .motion(motion)
                        .on_click(dispatch(sink, SnippetsMessage::ConfirmParamPrompt)),
                ),
        );

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 520.0)
    } else {
        520.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(280.0, 620.0)
    } else {
        620.0
    };

    Modal::new("snippets-param-prompt-modal", ct)
        .width(modal_w)
        .title(format!(
            "{}: {}",
            view.t("snippets.prompt.title"),
            prompt.snippet_title
        ))
        .icon(ICON_SNIPPETS_ASSET_PATH)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("snippets.action.close").into_owned())
        .scrollable(true)
        .max_height(modal_max_h)
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CancelParamPrompt))
        .child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(fields)
                .child(preview_box)
                .child(mode_selector)
                .child(remember_chk),
        )
        .into_any_element()
}

/// Renders the Add / Edit Command Snippet modal (`OVERLAY_EDITOR`).
pub fn render_editor_modal(
    editor: &SnippetEditorState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let motion = view.effective_motion();

    let title_key = if editor.editing_id.is_some() {
        "snippets.editor.title_edit"
    } else {
        "snippets.editor.title_new"
    };

    let render_field = |id: &'static str,
                        label_key: &'static str,
                        placeholder_key: &'static str,
                        field: EditorField| {
        let edit = editor.edit_for(field);
        let sel_sink = Rc::clone(sink);
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ct.text)
                    .child(view.t(label_key).into_owned()),
            )
            .child(
                TextInput::new(id, edit.text().to_string(), ct)
                    .selection(edit.selection_anchor(), edit.cursor())
                    .placeholder(view.t(placeholder_key).into_owned())
                    .focused(editor.focused_field == field)
                    .motion(motion)
                    .on_focus(dispatch(sink, SnippetsMessage::FocusEditorField(field)))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sel_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                SnippetsMessage::SetEditorSelection {
                                    field,
                                    anchor,
                                    cursor,
                                },
                            ),
                            window,
                            cx,
                        );
                    }),
            )
    };

    let shell_sink = Rc::clone(sink);
    let shell_control = SegmentedControl::new(
        "snippets-editor-shell",
        ShellHint::ALL
            .iter()
            .map(|s| SegmentedItem::new(s.short_label()))
            .collect(),
        editor.shell_hint.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        shell_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetEditorShell(ShellHint::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let os_sink = Rc::clone(sink);
    let os_control = SegmentedControl::new(
        "snippets-editor-os",
        OsHint::ALL
            .iter()
            .map(|o| SegmentedItem::new(o.short_label()))
            .collect(),
        editor.os_hint.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        os_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                SnippetsMessage::SetEditorOs(OsHint::from_index(idx)),
            ),
            window,
            cx,
        );
    });

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(render_field(
            "snippets-ed-title",
            "snippets.editor.field.title",
            "snippets.editor.placeholder.title",
            EditorField::Title,
        ))
        .child(render_field(
            "snippets-ed-command",
            "snippets.editor.field.command",
            "snippets.editor.placeholder.command",
            EditorField::Command,
        ))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("snippets.editor.vars_help").into_owned()),
        )
        .child(render_field(
            "snippets-ed-folder",
            "snippets.editor.field.folder",
            "snippets.editor.placeholder.folder",
            EditorField::Folder,
        ))
        .child(render_field(
            "snippets-ed-tags",
            "snippets.editor.field.tags",
            "snippets.editor.placeholder.tags",
            EditorField::Tags,
        ))
        .child(render_field(
            "snippets-ed-desc",
            "snippets.editor.field.description",
            "snippets.editor.placeholder.description",
            EditorField::Description,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "snippets-ed-shell-row",
                        view.t("snippets.editor.field.shell").into_owned(),
                        ct,
                    )
                    .stacked(true)
                    .control(shell_control)
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "snippets-ed-os-row",
                        view.t("snippets.editor.field.os").into_owned(),
                        ct,
                    )
                    .stacked(true)
                    .control(os_control)
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        "snippets-ed-fav",
                        view.t("snippets.editor.field.favorite").into_owned(),
                        editor.favorite,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, SnippetsMessage::ToggleEditorFavorite)),
                )
                .child(
                    ToggleRow::new(
                        "snippets-ed-auto",
                        view.t("snippets.editor.field.auto_execute").into_owned(),
                        editor.auto_execute,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, SnippetsMessage::ToggleEditorAutoExecute)),
                ),
        );

    if let Some(err_key) = &editor.validation_error {
        body = body.child(
            Banner::new("snippets-ed-err", view.t(err_key).into_owned(), ct)
                .tone(Tone::Danger)
                .icon(IconName::ShieldAlert)
                .motion(motion),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(6.0))
        .child(
            Button::new(
                "snippets-ed-cancel",
                view.t("snippets.action.cancel").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Secondary)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::CancelEditor)),
        )
        .child(
            Button::new(
                "snippets-ed-save",
                view.t("snippets.action.save").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Primary)
            .icon(IconName::Check)
            .motion(motion)
            .on_click(dispatch(sink, SnippetsMessage::SaveEditor)),
        );

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let modal_w = if vw > 1.0 {
        (vw - 40.0).clamp(320.0, 540.0)
    } else {
        540.0
    };
    let modal_max_h = if vh > 1.0 {
        (vh - 48.0).clamp(280.0, 660.0)
    } else {
        660.0
    };

    Modal::new("snippets-editor-modal", ct)
        .width(modal_w)
        .title(view.t(title_key).into_owned())
        .icon(ICON_SNIPPETS_ASSET_PATH)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("snippets.action.close").into_owned())
        .scrollable(true)
        .max_height(modal_max_h)
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CancelEditor))
        .child(body)
        .into_any_element()
}
