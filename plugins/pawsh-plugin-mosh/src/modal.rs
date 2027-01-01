//! Bilingual Mosh Quick Connect & Saved Profiles Editor Z5 modal
//! (`OverlayId("pawsh.mosh.connect")`).

use crate::PLUGIN_ID;
use crate::argv::MoshEnvironmentStatus;
use crate::i18n::MoshKey;
use crate::model::{MoshPluginConfig, MoshPredictMode, MoshProfile};
use crate::ui_plugin::{MoshDraftField, MoshUiMsg, MoshUiState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::{HostAction, PluginActions};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, ControlSize, Divider, IconButton, Modal,
    SectionHeader, SegmentedControl, SegmentedItem, TextInput, Tone, labeled_field, labeled_input,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Renders the centered Mosh Quick Connect & Profile Editor modal.
pub fn render_mosh_connect_modal(
    config: &MoshPluginConfig,
    env: &MoshEnvironmentStatus,
    ui_state: &MoshUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let draft = &ui_state.draft;
    let is_editing = draft.editing_id.is_some();

    let card_w = 580.0_f32;
    let max_h = 660.0_f32;

    // Only warn when mosh is missing from the system (ready status lives in Preferences -> Mosh).
    let env_ready = env.mosh_path.is_some() || (config.use_wsl_fallback && env.wsl_path.is_some());
    let env_banner = (!env_ready).then(|| {
        Banner::new("mosh-env-banner", view.msg(MoshKey::ModalEnvMissing), ct)
            .tone(Tone::Warning)
            .motion(motion)
    });

    // Saved profiles section
    let mut saved_section = div().flex().flex_col().gap(ui_rem(6.0)).child(
        SectionHeader::new(view.msg(MoshKey::ModalSectionSaved), ct)
            .trailing(config.profiles.len().to_string()),
    );

    if config.profiles.is_empty() {
        saved_section = saved_section.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(MoshKey::ModalNoSaved)),
        );
    } else {
        let mut list_col = div().flex().flex_col().gap(ui_rem(4.0));
        for (idx, profile) in config.profiles.iter().enumerate() {
            let is_selected = draft.editing_id.as_deref() == Some(profile.id.as_str());
            list_col = list_col.child(render_saved_profile_row(
                profile,
                idx,
                is_selected,
                view,
                motion,
                sink,
            ));
        }
        saved_section = saved_section.child(list_col);
    }

    // Editor form
    let editor_heading = if is_editing {
        view.msg(MoshKey::ModalSectionEditorEdit)
    } else {
        view.msg(MoshKey::ModalSectionEditorNew)
    };

    let new_btn_sink = Rc::clone(sink);
    let mut editor_header = SectionHeader::new(editor_heading, ct);
    if is_editing {
        editor_header = editor_header.trailing_element(
            Button::new("mosh-draft-new", view.msg(MoshKey::ModalBtnNew), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |window, cx| {
                    new_btn_sink(ACTIONS.message(MoshUiMsg::ResetDraft), window, cx);
                }),
        );
    }

    let predict_idx = MoshPredictMode::ALL
        .iter()
        .position(|&m| m == draft.predict)
        .unwrap_or(0);
    let predict_sink = Rc::clone(sink);
    let predict_seg = SegmentedControl::new(
        "mosh-draft-predict",
        MoshPredictMode::ALL
            .iter()
            .map(|m| SegmentedItem::new(view.msg(m.message_key())))
            .collect(),
        predict_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&mode) = MoshPredictMode::ALL.get(idx) {
            predict_sink(
                ACTIONS.message(MoshUiMsg::SetDraftPredict(mode)),
                window,
                cx,
            );
        }
    });

    let wsl_sink = Rc::clone(sink);
    let mut form_col = div()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(editor_header)
        .child(render_field(
            view.msg(MoshKey::ModalFieldName),
            MoshDraftField::Name,
            view.msg(MoshKey::ModalPlaceholderName),
            ui_state,
            view,
            motion,
            sink,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(div().flex_1().min_w(ui_rem(180.0)).child(render_field(
                    view.msg(MoshKey::ModalFieldHost),
                    MoshDraftField::Host,
                    view.msg(MoshKey::ModalPlaceholderHost),
                    ui_state,
                    view,
                    motion,
                    sink,
                )))
                .child(div().w(ui_rem(148.0)).flex_shrink_0().child(render_field(
                    view.msg(MoshKey::ModalFieldUsername),
                    MoshDraftField::Username,
                    view.msg(MoshKey::ModalPlaceholderUsername),
                    ui_state,
                    view,
                    motion,
                    sink,
                ))),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(div().w(ui_rem(116.0)).flex_shrink_0().child(render_field(
                    view.msg(MoshKey::ModalFieldSshPort),
                    MoshDraftField::SshPort,
                    "22",
                    ui_state,
                    view,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w(ui_rem(160.0)).child(render_field(
                    view.msg(MoshKey::ModalFieldUdpRange),
                    MoshDraftField::UdpRange,
                    "60000:61000",
                    ui_state,
                    view,
                    motion,
                    sink,
                ))),
        )
        .child(labeled_field(
            view.msg(MoshKey::ModalFieldPredict),
            predict_seg,
            ct,
        ))
        .child(render_field(
            view.msg(MoshKey::ModalFieldServerPath),
            MoshDraftField::ServerPath,
            view.msg(MoshKey::ModalPlaceholderServerPath),
            ui_state,
            view,
            motion,
            sink,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(ui_rem(8.0))
                .child(div().flex_1().min_w(ui_rem(220.0)).child(render_file_field(
                    view.msg(MoshKey::ModalFieldIdentity),
                    MoshDraftField::IdentityFile,
                    view.msg(MoshKey::ModalPlaceholderIdentity),
                    ui_state,
                    view,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w(ui_rem(160.0)).child(render_field(
                    view.msg(MoshKey::ModalFieldProxyJump),
                    MoshDraftField::ProxyJump,
                    view.msg(MoshKey::ModalPlaceholderProxyJump),
                    ui_state,
                    view,
                    motion,
                    sink,
                ))),
        )
        .child(
            Checkbox::new("mosh-draft-use-wsl", draft.use_wsl, IconName::Check, ct)
                .label(view.msg(MoshKey::ModalFieldUseWsl))
                .motion(motion)
                .on_toggle(move |window, cx| {
                    wsl_sink(ACTIONS.message(MoshUiMsg::ToggleDraftUseWsl), window, cx);
                }),
        );

    if draft.use_wsl {
        form_col = form_col.child(render_field(
            view.msg(MoshKey::ModalFieldWslDistro),
            MoshDraftField::WslDistro,
            view.msg(MoshKey::ModalPlaceholderWslDistro),
            ui_state,
            view,
            motion,
            sink,
        ));
    }

    if let Some(ref err_key) = draft.validation_error {
        form_col = form_col.child(
            Banner::new("mosh-draft-error", view.tr_dyn(err_key), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_only_sink = Rc::clone(sink);
    let connect_sink = Rc::clone(sink);
    let save_connect_sink = Rc::clone(sink);

    let editing_profile_id = draft.editing_id.clone();
    let mut footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(6.0));
    if let Some(edit_id) = editing_profile_id {
        let del_sink = Rc::clone(sink);
        footer = footer.justify_between().child(
            Button::new("mosh-modal-delete", view.msg(CoreKey::CommonDelete), ct)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(move |window, cx| {
                    del_sink(
                        ACTIONS.message(MoshUiMsg::DeleteProfile(edit_id.clone())),
                        window,
                        cx,
                    );
                }),
        );
    } else {
        footer = footer.justify_end();
    }
    let footer = footer.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_end()
            .gap(ui_rem(6.0))
            .child(
                Button::new("mosh-modal-cancel", view.msg(CoreKey::CommonCancel), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_sink(ACTIONS.message(MoshUiMsg::CloseModal), window, cx);
                    }),
            )
            .child(
                Button::new("mosh-modal-save", view.msg(MoshKey::ModalBtnSave), ct)
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        save_only_sink(
                            ACTIONS.message(MoshUiMsg::SaveDraft { connect: false }),
                            window,
                            cx,
                        );
                    }),
            )
            .child(
                Button::new("mosh-modal-connect", view.msg(MoshKey::ModalBtnConnect), ct)
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        connect_sink(ACTIONS.message(MoshUiMsg::ConnectDraft), window, cx);
                    }),
            )
            .child(
                Button::new(
                    "mosh-modal-save-connect",
                    view.msg(MoshKey::ModalBtnSaveConnect),
                    ct,
                )
                .variant(ButtonVariant::Primary)
                .size(ControlSize::Sm)
                .icon(IconName::Wifi)
                .motion(motion)
                .on_click(move |window, cx| {
                    save_connect_sink(
                        ACTIONS.message(MoshUiMsg::SaveDraft { connect: true }),
                        window,
                        cx,
                    );
                }),
            ),
    );

    let mut modal = Modal::new("mosh-connect-modal", ct)
        .width(card_w)
        .max_height(max_h)
        .scrollable(true)
        .title(view.msg(MoshKey::ModalTitle))
        .icon(IconName::Wifi)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .footer(footer)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_sink(ACTIONS.message(MoshUiMsg::CloseModal), window, cx);
        });
    if let Some(banner) = env_banner {
        modal = modal.child(banner);
    }
    modal
        .child(saved_section)
        .child(Divider::horizontal(ct))
        .child(Card::new(ct).padding(12.0).motion(motion).child(form_col))
        .into_any_element()
}

fn render_saved_profile_row(
    profile: &MoshProfile,
    idx: usize,
    is_editing: bool,
    view: &WorkspaceRenderView<'_>,
    motion: pawsh_ui::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;

    let connect_target = profile.to_session_target();
    let connect_sink = Rc::clone(sink);
    let fav_sink = Rc::clone(sink);
    let edit_sink = Rc::clone(sink);
    let del_sink = Rc::clone(sink);
    let fav_id = profile.id.clone();
    let edit_id = profile.id.clone();
    let del_id = profile.id.clone();

    div()
        .id(("mosh-saved-row", idx))
        .px(ui_rem(10.0))
        .py(ui_rem(7.0))
        .rounded(ui_rem(ct.radius_sm))
        .bg(if is_editing {
            ct.accent_subtle
        } else {
            theme.control_bg
        })
        .border_1()
        .border_color(if is_editing {
            theme.accent
        } else {
            ct.border_subtle
        })
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(ui_rem(8.0))
        .child(
            div()
                .flex_1()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(2.0))
                .child({
                    let mut title_row = div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(ui_rem(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(profile.display_name()),
                        );
                    if profile.predict != MoshPredictMode::Adaptive {
                        title_row = title_row.child(
                            Badge::new(view.msg(profile.predict.message_key()), ct)
                                .tone(Tone::Neutral),
                        );
                    }
                    title_row
                })
                .child(
                    div()
                        .min_w_0()
                        .text_size(ui_rem(11.0))
                        .text_color(theme.text_muted)
                        .truncate()
                        .child(format!(
                            "{} · UDP {}",
                            profile.display_address(),
                            profile.udp_port_range
                        )),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(ui_rem(4.0))
                .child(
                    IconButton::new(("mosh-fav", idx), IconName::Star, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .active(profile.favorite)
                        .tooltip(view.msg(MoshKey::ModalTooltipFavorite))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            fav_sink(
                                ACTIONS.message(MoshUiMsg::ToggleFavorite(fav_id.clone())),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new(("mosh-edit", idx), IconName::Edit, ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .active(is_editing)
                        .tooltip(view.msg(MoshKey::ModalTooltipEdit))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            edit_sink(
                                ACTIONS.message(MoshUiMsg::EditProfile(edit_id.clone())),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new(("mosh-del", idx), IconName::Trash, ct)
                        .variant(ButtonVariant::Ghost)
                        .danger_hover(true)
                        .size(ControlSize::Xs)
                        .tooltip(view.msg(MoshKey::ModalTooltipDelete))
                        .motion(motion)
                        .on_click(move |window, cx| {
                            del_sink(
                                ACTIONS.message(MoshUiMsg::DeleteProfile(del_id.clone())),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new(("mosh-go", idx), view.msg(MoshKey::ModalBtnConnect), ct)
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Xs)
                        .icon(IconName::Wifi)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            connect_sink(HostAction::CloseOverlay, window, cx);
                            connect_sink(HostAction::OpenTab(connect_target.clone()), window, cx);
                        }),
                ),
        )
        .into_any_element()
}

fn render_file_field(
    label: impl Into<SharedString>,
    field: MoshDraftField,
    placeholder: impl Into<SharedString>,
    ui_state: &MoshUiState,
    view: &WorkspaceRenderView<'_>,
    motion: pawsh_ui::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let state = ui_state.draft.field_state(field);
    let focused = ui_state.focused_field == Some(field);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let browse_sink = Rc::clone(sink);

    let input = TextInput::from_state(field.element_id(), state, ct)
        .placeholder(placeholder)
        .focused(focused)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(move |window, cx| {
            focus_sink(ACTIONS.message(MoshUiMsg::FocusField(field)), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(MoshUiMsg::SetFieldSelection {
                    field,
                    anchor,
                    cursor,
                }),
                window,
                cx,
            );
        });

    let input_row = pawsh_ui::browse_file_input_row(
        field.element_id(),
        input,
        None,
        view.i18n.as_ref(),
        ct,
        move |chosen, window, cx| {
            browse_sink(
                ACTIONS.message(MoshUiMsg::SetFieldText {
                    field,
                    text: chosen,
                }),
                window,
                cx,
            );
        },
    )
    .size(ControlSize::Sm)
    .motion(motion);

    labeled_field(label, input_row, ct).into_any_element()
}

fn render_field(
    label: impl Into<SharedString>,
    field: MoshDraftField,
    placeholder: impl Into<SharedString>,
    ui_state: &MoshUiState,
    view: &WorkspaceRenderView<'_>,
    motion: pawsh_ui::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let state = ui_state.draft.field_state(field);
    let focused = ui_state.focused_field == Some(field);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

    labeled_input(
        label,
        TextInput::from_state(field.element_id(), state, ct)
            .placeholder(placeholder)
            .focused(focused)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(move |window, cx| {
                focus_sink(ACTIONS.message(MoshUiMsg::FocusField(field)), window, cx);
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                sel_sink(
                    ACTIONS.message(MoshUiMsg::SetFieldSelection {
                        field,
                        anchor,
                        cursor,
                    }),
                    window,
                    cx,
                );
            }),
        ct,
    )
    .into_any_element()
}
