//! Centered Z5 Create / Edit Runbook modal overlay (`OVERLAY_EDITOR`) for `pawsh.runbooks`.

use crate::PLUGIN_ID;
use crate::i18n::RunbooksKey;
use crate::state::{EditorFocus, RunbookEditorState, RunbooksMessage};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div};
use pawsh_core::CoreKey;
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Banner, Button, ButtonVariant, Card, ControlSize, IconButton, Modal, SectionHeader, TextInput,
    Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

fn dispatch(
    sink: &HostActionSink,
    msg: RunbooksMessage,
) -> impl Fn(&mut gpui_kit::Window, &mut gpui_kit::App) + 'static {
    let sink = Rc::clone(sink);
    move |window, cx| {
        sink(ACTIONS.message(msg.clone()), window, cx);
    }
}

/// Renders the Add / Edit Runbook modal overlay (`OVERLAY_EDITOR`).
pub fn render_editor_modal(
    editor: &RunbookEditorState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme.as_ref();
    let ct = &theme.components;
    let density = view.density();
    let motion = view.effective_motion();
    let field_gap = density.form_field_gap;

    let title_key = if editor.editing_id.is_some() {
        RunbooksKey::EditorTitleEdit
    } else {
        RunbooksKey::EditorTitleNew
    };

    let render_meta_field = |id: &'static str,
                             label_key: RunbooksKey,
                             placeholder_key: RunbooksKey,
                             edit: &pawsh_ui::components::TextEditState,
                             focus: EditorFocus| {
        let sel_sink = Rc::clone(sink);
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(4.0))
            .child(
                div()
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(ct.text)
                    .child(view.msg(label_key)),
            )
            .child(
                TextInput::new(id, edit.text().to_string(), ct)
                    .selection(edit.selection_anchor(), edit.cursor())
                    .placeholder(view.msg(placeholder_key))
                    .focused(editor.focus == focus)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_focus(dispatch(sink, RunbooksMessage::FocusEditor(focus)))
                    .on_selection_change(move |anchor, cursor, window, cx| {
                        sel_sink(
                            ACTIONS.message(RunbooksMessage::SetEditorSelection {
                                focus,
                                anchor,
                                cursor,
                            }),
                            window,
                            cx,
                        );
                    }),
            )
    };

    let mut steps_col = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(field_gap))
        .child(
            SectionHeader::new(view.msg(RunbooksKey::DrawerStepsSection), ct).trailing_element(
                Button::new(
                    "runbooks-ed-add-step",
                    view.msg(RunbooksKey::ActionAddStep),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::Plus)
                .motion(motion)
                .on_click(dispatch(sink, RunbooksMessage::EditorAddStep)),
            ),
        );

    let total_steps = editor.steps.len();
    for (idx, step) in editor.steps.iter().enumerate() {
        let title_focus = EditorFocus::StepTitle(idx);
        let notes_focus = EditorFocus::StepNotes(idx);
        let lang_focus = EditorFocus::StepLanguage(idx);
        let cmd_focus = EditorFocus::StepCommand(idx);

        let sel_title = Rc::clone(sink);
        let sel_notes = Rc::clone(sink);
        let sel_lang = Rc::clone(sink);
        let sel_cmd = Rc::clone(sink);

        let step_header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui_rem(6.0))
                    .child(
                        div()
                            .font_family("monospace")
                            .text_size(ui_rem(11.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .child(format!("#{}", idx + 1)),
                    )
                    .child(
                        div().w(ui_rem(78.0)).child(
                            TextInput::new(
                                SharedString::from(format!("runbooks-ed-step-lang-{idx}")),
                                step.language.text().to_string(),
                                ct,
                            )
                            .selection(step.language.selection_anchor(), step.language.cursor())
                            .placeholder(view.msg(RunbooksKey::EditorStepLangPlaceholder))
                            .focused(editor.focus == lang_focus)
                            .size(ControlSize::Xs)
                            .motion(motion)
                            .on_focus(dispatch(sink, RunbooksMessage::FocusEditor(lang_focus)))
                            .on_selection_change(
                                move |anchor, cursor, window, cx| {
                                    sel_lang(
                                        ACTIONS.message(RunbooksMessage::SetEditorSelection {
                                            focus: lang_focus,
                                            anchor,
                                            cursor,
                                        }),
                                        window,
                                        cx,
                                    );
                                },
                            ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(ui_rem(2.0))
                    .child(
                        IconButton::new(
                            SharedString::from(format!("runbooks-ed-step-up-{idx}")),
                            IconName::ArrowUp,
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon_size(11.0)
                        .disabled(idx == 0)
                        .tooltip(view.msg(RunbooksKey::TooltipMoveStepUp))
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            RunbooksMessage::EditorMoveStep {
                                index: idx,
                                up: true,
                            },
                        )),
                    )
                    .child(
                        IconButton::new(
                            SharedString::from(format!("runbooks-ed-step-dn-{idx}")),
                            IconName::ArrowDown,
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon_size(11.0)
                        .disabled(idx + 1 >= total_steps)
                        .tooltip(view.msg(RunbooksKey::TooltipMoveStepDown))
                        .motion(motion)
                        .on_click(dispatch(
                            sink,
                            RunbooksMessage::EditorMoveStep {
                                index: idx,
                                up: false,
                            },
                        )),
                    )
                    .child(
                        IconButton::new(
                            SharedString::from(format!("runbooks-ed-step-del-{idx}")),
                            IconName::Trash,
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .icon_size(11.0)
                        .disabled(total_steps <= 1)
                        .tooltip(view.msg(RunbooksKey::TooltipRemoveStep))
                        .motion(motion)
                        .on_click(dispatch(sink, RunbooksMessage::EditorRemoveStep(idx))),
                    ),
            );

        let step_card = Card::new(ct)
            .padding(density.card_pad.clamp(8.0, 12.0))
            .gap(6.0)
            .child(step_header)
            .child(
                TextInput::new(
                    SharedString::from(format!("runbooks-ed-step-title-{idx}")),
                    step.title.text().to_string(),
                    ct,
                )
                .selection(step.title.selection_anchor(), step.title.cursor())
                .placeholder(view.msg(RunbooksKey::EditorStepTitlePlaceholder))
                .focused(editor.focus == title_focus)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch(sink, RunbooksMessage::FocusEditor(title_focus)))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_title(
                        ACTIONS.message(RunbooksMessage::SetEditorSelection {
                            focus: title_focus,
                            anchor,
                            cursor,
                        }),
                        window,
                        cx,
                    );
                }),
            )
            .child(
                TextInput::new(
                    SharedString::from(format!("runbooks-ed-step-notes-{idx}")),
                    step.notes.text().to_string(),
                    ct,
                )
                .selection(step.notes.selection_anchor(), step.notes.cursor())
                .placeholder(view.msg(RunbooksKey::EditorStepNotesPlaceholder))
                .focused(editor.focus == notes_focus)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch(sink, RunbooksMessage::FocusEditor(notes_focus)))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_notes(
                        ACTIONS.message(RunbooksMessage::SetEditorSelection {
                            focus: notes_focus,
                            anchor,
                            cursor,
                        }),
                        window,
                        cx,
                    );
                }),
            )
            .child(
                TextInput::new(
                    SharedString::from(format!("runbooks-ed-step-cmd-{idx}")),
                    step.command.text().to_string(),
                    ct,
                )
                .selection(step.command.selection_anchor(), step.command.cursor())
                .placeholder(view.msg(RunbooksKey::EditorStepCommandPlaceholder))
                .focused(editor.focus == cmd_focus)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(dispatch(sink, RunbooksMessage::FocusEditor(cmd_focus)))
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_cmd(
                        ACTIONS.message(RunbooksMessage::SetEditorSelection {
                            focus: cmd_focus,
                            anchor,
                            cursor,
                        }),
                        window,
                        cx,
                    );
                }),
            );

        steps_col = steps_col.child(step_card);
    }

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(field_gap))
        .child(render_meta_field(
            "runbooks-ed-name",
            RunbooksKey::EditorFieldName,
            RunbooksKey::EditorFieldNamePlaceholder,
            &editor.name,
            EditorFocus::Name,
        ))
        .child(render_meta_field(
            "runbooks-ed-desc",
            RunbooksKey::EditorFieldDescription,
            RunbooksKey::EditorFieldDescriptionPlaceholder,
            &editor.description,
            EditorFocus::Description,
        ))
        .child(render_meta_field(
            "runbooks-ed-tags",
            RunbooksKey::EditorFieldTags,
            RunbooksKey::EditorFieldTagsPlaceholder,
            &editor.tags,
            EditorFocus::Tags,
        ))
        .child(steps_col);

    if let Some(err_key) = editor.validation_error {
        body = body.child(
            Banner::new("runbooks-ed-err", view.msg(err_key), ct)
                .tone(Tone::Danger)
                .icon(IconName::AlertCircle)
                .motion(motion),
        );
    }

    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(6.0))
        .child(
            Button::new("runbooks-ed-cancel", view.msg(CoreKey::CommonCancel), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, RunbooksMessage::CancelEditor)),
        )
        .child(
            Button::new("runbooks-ed-save", view.msg(CoreKey::CommonSave), ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch(sink, RunbooksMessage::SaveEditor)),
        );

    Modal::new("runbooks-editor-modal", ct)
        .width(620.0)
        .title(view.msg(title_key))
        .icon(IconName::FileText)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .scrollable(true)
        .max_height(680.0)
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, RunbooksMessage::CancelEditor))
        .child(body)
        .into_any_element()
}
