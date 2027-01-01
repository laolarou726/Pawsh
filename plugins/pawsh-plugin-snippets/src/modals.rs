//! Floating Z5 modal overlays for `pawsh.snippets`:
//! 1. Quick Run fuzzy snippet picker (`OVERLAY_QUICK_RUN`)
//! 2. Interactive Parameter Prompt modal (`OVERLAY_PARAM_PROMPT`)
//! 3. Add / Edit Command Snippet modal (`OVERLAY_EDITOR`)

use crate::PLUGIN_ID;
use crate::i18n::SnippetsKey;
use crate::model::{ExecutionMode, OsHint, ShellHint};
use crate::search::{SnippetFilter, search_snippets};
use crate::state::{
    EditorField, LaunchSnippetRequest, ParamPromptState, SnippetEditorState, SnippetsMessage,
    SnippetsRuntime, collect_broadcast_session_ids,
};
use crate::template::extract_interactive_vars;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ListSizingBehavior, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, div, px,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, Chip, ControlSize, Divider, EmptyState,
    ListRow, Modal, SearchInput, SectionHeader, SegmentedControl, SegmentedItem,
    SegmentedPillStyle, SettingRow, SettingsGroup, TextInput, ToggleRow, Tone, VirtualList,
    VirtualScrollHandle,
};
use pawsh_ui::motion::SmoothScrollExt;
use pawsh_ui::ui_rem;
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

struct QuickRunRowData {
    id: String,
    title: String,
    subtitle: String,
    favorite: bool,
    vars_badge: Option<SharedString>,
}

/// Renders the Quick Run fuzzy snippet picker modal (`OVERLAY_QUICK_RUN`).
pub fn render_quick_run_modal(
    state: &SnippetsRuntime,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_quick_run_modal_with_scroll(state, None, view, sink)
}

/// Renders the Quick Run fuzzy snippet picker modal (`OVERLAY_QUICK_RUN`) with optional
/// keyboard-synchronized [`VirtualScrollHandle`].
pub fn render_quick_run_modal_with_scroll(
    state: &SnippetsRuntime,
    scroll_handle: Option<&VirtualScrollHandle>,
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
    .placeholder(view.msg(SnippetsKey::QuickRunPlaceholder))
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
            .map(|m| SegmentedItem::new(view.msg(m.key())))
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

    let list_el: AnyElement = if results.is_empty() {
        div()
            .id("snippets-quick-run-list")
            .w_full()
            .child(
                EmptyState::new(view.msg(SnippetsKey::QuickRunEmpty), ct)
                    .icon(IconName::Code)
                    .motion(motion),
            )
            .into_any_element()
    } else {
        let rows: Rc<Vec<QuickRunRowData>> = Rc::new(
            results
                .iter()
                .map(|scored| {
                    let s = &scored.snippet;
                    let vars_count = extract_interactive_vars(&s.command, &s.param_defaults).len();
                    let subtitle = match &s.folder {
                        Some(folder) => format!("{folder} · {}", s.command),
                        None => s.command.clone(),
                    };
                    QuickRunRowData {
                        id: s.id.clone(),
                        title: s.title.clone(),
                        subtitle,
                        favorite: s.favorite,
                        vars_badge: (vars_count > 0)
                            .then(|| view.fmt(SnippetsKey::quick_run_vars_badge(vars_count))),
                    }
                })
                .collect(),
        );
        let selected_idx = state.quick_run_selected;
        let mode = state.quick_run_mode;
        let comp_copy = *ct;
        let list_sink = Rc::clone(sink);
        let active_target = Rc::new(active_target);
        let active_title = Rc::new(active_title);
        let active_cwd = Rc::new(active_cwd);
        let broadcast_targets = Rc::new(broadcast_targets);

        let mut list = VirtualList::uniform_measured_item(
            "snippets-quick-run-list",
            rows.len(),
            move |idx, _, _| {
                let Some(item) = rows.get(idx) else {
                    return div().into_any_element();
                };
                let mut row =
                    ListRow::new(("snippets-qr-row", idx), item.title.clone(), &comp_copy)
                        .subtitle(item.subtitle.clone())
                        .icon(if item.favorite {
                            IconName::Star
                        } else {
                            IconName::Code
                        })
                        .selected(idx == selected_idx)
                        .motion(motion)
                        .on_click(dispatch(
                            &list_sink,
                            SnippetsMessage::LaunchSnippet(Box::new(LaunchSnippetRequest {
                                snippet_id: item.id.clone(),
                                mode,
                                active_session: active_sid,
                                target: (*active_target).clone(),
                                session_title: (*active_title).clone(),
                                cwd: (*active_cwd).clone(),
                                broadcast_targets: (*broadcast_targets).clone(),
                            })),
                        ));
                if let Some(ref badge) = item.vars_badge {
                    row = row.trailing(
                        Badge::new(badge.clone(), &comp_copy)
                            .tone(Tone::Accent)
                            .size(ControlSize::Xs),
                    );
                }
                row.into_any_element()
            },
        )
        .sizing_behavior(ListSizingBehavior::Infer)
        .row_gap(ui_rem(4.0))
        .motion(motion);
        if let Some(handle) = scroll_handle {
            list = list.track_scroll(handle);
        }
        list.w_full().max_h(ui_rem(340.0)).into_any_element()
    };

    let modal_w = 580.0_f32;
    let modal_max_h = 640.0_f32;

    Modal::new("snippets-quick-run-modal", ct)
        .width(modal_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .title(view.msg(SnippetsKey::QuickRunTitle))
        .icon(IconName::Code)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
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
                .child(list_el),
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
    let mut has_any_choice = false;
    for (idx, (spec, edit)) in prompt.vars.iter().zip(prompt.inputs.iter()).enumerate() {
        let focused = idx == prompt.focused_index;

        let mut field_header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(ui_rem(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(12.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if focused { theme.accent } else { ct.text })
                    .truncate()
                    .child(spec.display_label().to_string()),
            );
        if spec.display_label() != spec.name {
            field_header = field_header.child(
                div()
                    .flex_shrink_0()
                    .font_family("monospace")
                    .text_size(ui_rem(10.5))
                    .text_color(theme.text_muted)
                    .child(format!("{{{{{}}}}}", spec.name)),
            );
        }

        let control: AnyElement = if spec.is_choice() {
            has_any_choice = true;
            let selected_choice = spec.selected_choice_index(edit.text());
            if spec.choices.len() <= 5 {
                let choice_sink = Rc::clone(sink);
                let seg = SegmentedControl::new(
                    SharedString::from(format!("snippets-param-choice-{idx}")),
                    spec.choices
                        .iter()
                        .map(|opt| SegmentedItem::new(opt.clone()))
                        .collect(),
                    selected_choice,
                    ct,
                )
                .pill_style(SegmentedPillStyle::Accent)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_change(move |choice_index, window, cx| {
                    choice_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SnippetsMessage::SelectParamChoice {
                                index: idx,
                                choice_index,
                            },
                        ),
                        window,
                        cx,
                    );
                });
                div()
                    .w_full()
                    .rounded(ui_rem(8.0))
                    .border_1()
                    .border_color(if focused {
                        theme.accent
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .p(px(1.0))
                    .child(seg)
                    .into_any_element()
            } else {
                // Compact dropdown picker for >5 choices (keyboard navigable via Up/Down/Space/1-9)
                let current_val = spec
                    .choices
                    .get(selected_choice)
                    .cloned()
                    .unwrap_or_default();
                let is_open = prompt.open_dropdown_index == Some(idx);
                let toggle_btn = Button::new(
                    SharedString::from(format!("snippets-param-dd-btn-{idx}")),
                    format!(
                        "{current_val} ({})",
                        view.fmt(SnippetsKey::prompt_choice_dropdown(spec.choices.len()))
                    ),
                    ct,
                )
                .variant(if focused {
                    ButtonVariant::Subtle
                } else {
                    ButtonVariant::Secondary
                })
                .size(ControlSize::Sm)
                .icon(if is_open {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                })
                .motion(motion)
                .on_click(dispatch(sink, SnippetsMessage::ToggleParamDropdown(idx)));

                let mut box_el = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(toggle_btn);
                if is_open {
                    let mut opts = div()
                        .id(SharedString::from(format!("snippets-param-dd-opts-{idx}")))
                        .w_full()
                        .max_h(ui_rem(140.0))
                        .overflow_y_scroll()
                        .p(px(4.0))
                        .rounded(ui_rem(6.0))
                        .bg(ct.elevated)
                        .border_1()
                        .border_color(ct.border_overlay)
                        .flex()
                        .flex_wrap()
                        .gap(px(4.0));
                    for (cidx, opt) in spec.choices.iter().enumerate() {
                        opts = opts.child(
                            Chip::new(
                                SharedString::from(format!("snippets-param-opt-{idx}-{cidx}")),
                                opt.clone(),
                                ct,
                            )
                            .active(cidx == selected_choice)
                            .bordered(true)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(dispatch(
                                sink,
                                SnippetsMessage::SelectParamChoice {
                                    index: idx,
                                    choice_index: cidx,
                                },
                            )),
                        );
                    }
                    box_el = box_el.child(opts.smooth_scroll().motion(motion));
                }
                box_el.into_any_element()
            }
        } else {
            let sel_sink = Rc::clone(sink);
            let placeholder = view.fmt(SnippetsKey::prompt_placeholder(&spec.name));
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
            })
            .into_any_element()
        };

        fields = fields.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(field_header)
                .child(control),
        );
    }
    if has_any_choice {
        fields = fields.child(
            div()
                .text_size(ui_rem(10.5))
                .text_color(theme.text_muted)
                .child(view.msg(SnippetsKey::PromptChoiceHint)),
        );
    }

    let preview_box = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(SectionHeader::new(view.msg(SnippetsKey::PromptPreview), ct))
        .child(
            div()
                .id("snippets-param-preview-scroll")
                .w_full()
                .min_w(ui_rem(0.0))
                .overflow_x_scroll()
                .whitespace_nowrap()
                .px(ui_rem(10.0))
                .py(ui_rem(8.0))
                .rounded(ui_rem(6.0))
                .bg(ct.elevated)
                .border_1()
                .border_color(ct.border_subtle)
                .font_family(platform_mono_font())
                .text_size(ui_rem(12.0))
                .text_color(ct.text)
                .child(prompt.rendered_preview())
                .smooth_scroll()
                .motion(motion),
        );

    let mode_sink = Rc::clone(sink);
    let mode_selector = SegmentedControl::new(
        "snippets-param-mode",
        ExecutionMode::ALL
            .iter()
            .map(|m| SegmentedItem::new(view.msg(m.key())))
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
    .label(view.msg(SnippetsKey::PromptRememberDefaults))
    .motion(motion)
    .on_toggle(dispatch(sink, SnippetsMessage::ToggleParamSaveDefaults));

    let confirm_label = view.msg(prompt.mode.key());
    let footer = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(6.0))
        .child(
            Button::new("snippets-param-cancel", view.msg(CoreKey::CommonCancel), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, SnippetsMessage::CancelParamPrompt)),
        )
        .child(
            Button::new("snippets-param-confirm", confirm_label, ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch(sink, SnippetsMessage::ConfirmParamPrompt)),
        );

    let modal_w = 540.0_f32;
    let modal_max_h = 640.0_f32;

    Modal::new("snippets-param-prompt-modal", ct)
        .width(modal_w)
        .title(format!(
            "{}: {}",
            view.msg(SnippetsKey::PromptTitle),
            prompt.snippet_title
        ))
        .icon(IconName::Code)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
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
        SnippetsKey::EditorTitleEdit
    } else {
        SnippetsKey::EditorTitleNew
    };

    let render_field = |id: &'static str,
                        label_key: SnippetsKey,
                        placeholder_key: SnippetsKey,
                        field: EditorField| {
        let edit = editor.edit_for(field);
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

    let mut shell_control = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, s) in ShellHint::ALL.iter().enumerate() {
        let shell_sink = Rc::clone(sink);
        let hint = *s;
        shell_control = shell_control.child(
            Chip::new(("snippets-editor-shell", idx), view.msg(s.key()), ct)
                .active(editor.shell_hint == hint)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |window, cx| {
                    shell_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            SnippetsMessage::SetEditorShell(hint),
                        ),
                        window,
                        cx,
                    );
                }),
        );
    }

    let os_sink = Rc::clone(sink);
    let os_control = SegmentedControl::new(
        "snippets-editor-os",
        OsHint::ALL
            .iter()
            .map(|o| SegmentedItem::new(view.msg(o.key())))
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
            SnippetsKey::EditorFieldTitle,
            SnippetsKey::EditorPlaceholderTitle,
            EditorField::Title,
        ))
        .child(render_field(
            "snippets-ed-command",
            SnippetsKey::EditorFieldCommand,
            SnippetsKey::EditorPlaceholderCommand,
            EditorField::Command,
        ))
        .child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(theme.text_muted)
                .child(view.msg(SnippetsKey::EditorVarsHelp)),
        )
        .child(render_field(
            "snippets-ed-folder",
            SnippetsKey::EditorFieldFolder,
            SnippetsKey::EditorPlaceholderFolder,
            EditorField::Folder,
        ))
        .child(render_field(
            "snippets-ed-tags",
            SnippetsKey::EditorFieldTags,
            SnippetsKey::EditorPlaceholderTags,
            EditorField::Tags,
        ))
        .child(render_field(
            "snippets-ed-desc",
            SnippetsKey::EditorFieldDescription,
            SnippetsKey::EditorPlaceholderDescription,
            EditorField::Description,
        ))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new(
                        "snippets-ed-shell-row",
                        view.msg(SnippetsKey::EditorFieldShell),
                        ct,
                    )
                    .stacked(true)
                    .control(shell_control)
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "snippets-ed-os-row",
                        view.msg(SnippetsKey::EditorFieldOs),
                        ct,
                    )
                    .stacked(true)
                    .control(os_control)
                    .motion(motion),
                )
                .child(
                    ToggleRow::new(
                        "snippets-ed-fav",
                        view.msg(SnippetsKey::EditorFieldFavorite),
                        editor.favorite,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, SnippetsMessage::ToggleEditorFavorite)),
                )
                .child(
                    ToggleRow::new(
                        "snippets-ed-auto",
                        view.msg(SnippetsKey::EditorFieldAutoExecute),
                        editor.auto_execute,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(dispatch(sink, SnippetsMessage::ToggleEditorAutoExecute)),
                ),
        );

    if let Some(err_key) = &editor.validation_error {
        body = body.child(
            Banner::new("snippets-ed-err", view.tr_dyn(err_key), ct)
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
            Button::new("snippets-ed-cancel", view.msg(CoreKey::CommonCancel), ct)
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(dispatch(sink, SnippetsMessage::CancelEditor)),
        )
        .child(
            Button::new("snippets-ed-save", view.msg(CoreKey::CommonSave), ct)
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Check)
                .motion(motion)
                .on_click(dispatch(sink, SnippetsMessage::SaveEditor)),
        );

    let modal_w = 580.0_f32;
    let modal_max_h = 680.0_f32;

    Modal::new("snippets-editor-modal", ct)
        .width(modal_w)
        .title(view.msg(title_key))
        .icon(IconName::Code)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .scrollable(true)
        .max_height(modal_max_h)
        .footer(footer)
        .motion(motion)
        .on_dismiss(dispatch(sink, SnippetsMessage::CancelEditor))
        .child(body)
        .into_any_element()
}
