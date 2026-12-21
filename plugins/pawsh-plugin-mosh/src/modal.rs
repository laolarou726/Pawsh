//! Bilingual Mosh Quick Connect & Saved Profiles Editor Z5 modal
//! (`OverlayId("pawsh.mosh.connect")`).

use crate::PLUGIN_ID;
use crate::argv::MoshEnvironmentStatus;
use crate::model::{MoshPluginConfig, MoshPredictMode, MoshProfile};
use crate::ui_plugin::{MoshDraftField, MoshUiMsg, MoshUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Checkbox, ControlSize, Divider, IconButton, Modal,
    SectionHeader, SegmentedControl, SegmentedItem, TextInput, Tone,
};
use pawsh_ui::{GlassTokens, HostActionSink, ICON_SM, IconName, WorkspaceRenderView};
use std::rc::Rc;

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
    let glass = GlassTokens::from_theme(theme);
    let motion = view.effective_motion();
    let draft = &ui_state.draft;
    let is_editing = draft.editing_id.is_some();

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(340.0, 560.0)
    } else {
        560.0
    };
    let max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 48.0).max(300.0)
    } else {
        680.0
    };

    // Environment status banner
    let env_banner = if let Some(ref p) = env.mosh_path {
        let p_str = p.to_string_lossy().into_owned();
        Banner::new(
            "mosh-env-banner",
            view.t_args("mosh.modal.env_native", &[("path", &p_str)]),
            ct,
        )
        .tone(Tone::Success)
        .motion(motion)
    } else if config.use_wsl_fallback
        && let Some(ref p) = env.wsl_path
    {
        let p_str = p.to_string_lossy().into_owned();
        Banner::new(
            "mosh-env-banner",
            view.t_args("mosh.modal.env_wsl", &[("path", &p_str)]),
            ct,
        )
        .tone(Tone::Accent)
        .motion(motion)
    } else {
        Banner::new(
            "mosh-env-banner",
            view.t("mosh.modal.env_missing").into_owned(),
            ct,
        )
        .tone(Tone::Warning)
        .motion(motion)
    };

    // Saved profiles section
    let mut saved_section = div().flex().flex_col().gap(px(6.0)).child(
        SectionHeader::new(view.t("mosh.modal.section_saved").into_owned(), ct)
            .trailing(config.profiles.len().to_string()),
    );

    if config.profiles.is_empty() {
        saved_section = saved_section.child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("mosh.modal.no_saved").into_owned()),
        );
    } else {
        let mut list_col = div().flex().flex_col().gap(px(4.0));
        for (idx, profile) in config.profiles.iter().enumerate() {
            list_col = list_col.child(render_saved_profile_row(
                profile, idx, view, &glass, motion, sink,
            ));
        }
        saved_section = saved_section.child(list_col);
    }

    // Editor form
    let editor_heading = if is_editing {
        view.t("mosh.modal.section_editor_edit").into_owned()
    } else {
        view.t("mosh.modal.section_editor_new").into_owned()
    };

    let new_btn_sink = Rc::clone(sink);
    let mut editor_header = SectionHeader::new(editor_heading, ct);
    if is_editing {
        editor_header = editor_header.trailing_element(
            Button::new(
                "mosh-draft-new",
                view.t("mosh.modal.btn_new").into_owned(),
                ct,
            )
            .variant(ButtonVariant::Ghost)
            .size(ControlSize::Xs)
            .motion(motion)
            .on_click(move |window, cx| {
                new_btn_sink(
                    HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::ResetDraft),
                    window,
                    cx,
                );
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
            .map(|m| SegmentedItem::new(view.t(m.i18n_key()).into_owned()))
            .collect(),
        predict_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&mode) = MoshPredictMode::ALL.get(idx) {
            predict_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::SetDraftPredict(mode)),
                window,
                cx,
            );
        }
    });

    let wsl_sink = Rc::clone(sink);
    let mut form_col = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(editor_header)
        .child(render_field(
            &view.t("mosh.modal.field_name"),
            MoshDraftField::Name,
            &view.t("mosh.modal.placeholder_name"),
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
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_field(
                    &view.t("mosh.modal.field_host"),
                    MoshDraftField::Host,
                    &view.t("mosh.modal.placeholder_host"),
                    ui_state,
                    view,
                    motion,
                    sink,
                )))
                .child(div().w(px(140.0)).flex_shrink_0().child(render_field(
                    &view.t("mosh.modal.field_username"),
                    MoshDraftField::Username,
                    &view.t("mosh.modal.placeholder_username"),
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
                .gap(px(8.0))
                .child(div().w(px(110.0)).flex_shrink_0().child(render_field(
                    &view.t("mosh.modal.field_ssh_port"),
                    MoshDraftField::SshPort,
                    "22",
                    ui_state,
                    view,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_field(
                    &view.t("mosh.modal.field_udp_range"),
                    MoshDraftField::UdpRange,
                    "60000:61000",
                    ui_state,
                    view,
                    motion,
                    sink,
                ))),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .child(view.t("mosh.modal.field_predict").into_owned()),
                )
                .child(predict_seg),
        )
        .child(render_field(
            &view.t("mosh.modal.field_server_path"),
            MoshDraftField::ServerPath,
            &view.t("mosh.modal.placeholder_server_path"),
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
                .gap(px(8.0))
                .child(div().flex_1().min_w(px(0.0)).child(render_field(
                    &view.t("mosh.modal.field_identity"),
                    MoshDraftField::IdentityFile,
                    &view.t("mosh.modal.placeholder_identity"),
                    ui_state,
                    view,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w(px(0.0)).child(render_field(
                    &view.t("mosh.modal.field_proxy_jump"),
                    MoshDraftField::ProxyJump,
                    &view.t("mosh.modal.placeholder_proxy_jump"),
                    ui_state,
                    view,
                    motion,
                    sink,
                ))),
        )
        .child(
            Checkbox::new("mosh-draft-use-wsl", draft.use_wsl, IconName::Check, ct)
                .label(view.t("mosh.modal.field_use_wsl").into_owned())
                .motion(motion)
                .on_toggle(move |window, cx| {
                    wsl_sink(
                        HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::ToggleDraftUseWsl),
                        window,
                        cx,
                    );
                }),
        );

    if draft.use_wsl {
        form_col = form_col.child(render_field(
            &view.t("mosh.modal.field_wsl_distro"),
            MoshDraftField::WslDistro,
            &view.t("mosh.modal.placeholder_wsl_distro"),
            ui_state,
            view,
            motion,
            sink,
        ));
    }

    if let Some(ref err_key) = draft.validation_error {
        let msg = {
            let localized = view.t(err_key);
            if localized.as_ref() == err_key.as_str() {
                err_key.clone()
            } else {
                localized.into_owned()
            }
        };
        form_col = form_col.child(
            Banner::new("mosh-draft-error", msg, ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_only_sink = Rc::clone(sink);
    let connect_sink = Rc::clone(sink);
    let save_connect_sink = Rc::clone(sink);

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(view.t("mosh.modal.footer_hint").into_owned()),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "mosh-modal-cancel",
                        view.t("mosh.modal.btn_cancel").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        cancel_sink(
                            HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::CloseModal),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "mosh-modal-save",
                        view.t("mosh.modal.btn_save").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        save_only_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                MoshUiMsg::SaveDraft { connect: false },
                            ),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "mosh-modal-connect",
                        view.t("mosh.modal.btn_connect").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        connect_sink(
                            HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::ConnectDraft),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "mosh-modal-save-connect",
                        view.t("mosh.modal.btn_save_connect").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Wifi)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        save_connect_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                MoshUiMsg::SaveDraft { connect: true },
                            ),
                            window,
                            cx,
                        );
                    }),
                ),
        );

    Modal::new("mosh-connect-modal", ct)
        .width(card_w)
        .max_height(max_h)
        .scrollable(true)
        .title(view.t("mosh.modal.title").into_owned())
        .icon(IconName::Wifi)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("mosh.modal.tooltip_close").into_owned())
        .footer(footer)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::CloseModal),
                window,
                cx,
            );
        })
        .child(env_banner)
        .child(saved_section)
        .child(Divider::horizontal(ct))
        .child(Card::new(ct).padding(12.0).motion(motion).child(form_col))
        .into_any_element()
}

fn render_saved_profile_row(
    profile: &MoshProfile,
    idx: usize,
    view: &WorkspaceRenderView<'_>,
    glass: &GlassTokens,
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
        .px(px(10.0))
        .py(px(7.0))
        .rounded(px(ct.radius_sm))
        .bg(glass.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .truncate()
                                .child(profile.display_name()),
                        )
                        .child(
                            Badge::new(view.t(profile.predict.i18n_key()).into_owned(), ct)
                                .tone(Tone::Neutral),
                        ),
                )
                .child(
                    div()
                        .min_w_0()
                        .text_size(px(11.0))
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
                .gap(px(4.0))
                .child(
                    IconButton::new(("mosh-fav", idx), IconName::Star, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .active(profile.favorite)
                        .tooltip(view.t("mosh.modal.tooltip_favorite").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            fav_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    MoshUiMsg::ToggleFavorite(fav_id.clone()),
                                ),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new(("mosh-edit", idx), IconName::Edit, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("mosh.modal.tooltip_edit").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            edit_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    MoshUiMsg::EditProfile(edit_id.clone()),
                                ),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    IconButton::new(("mosh-del", idx), IconName::Trash, ct)
                        .variant(ButtonVariant::Ghost)
                        .box_size(24.0)
                        .icon_size(ICON_SM)
                        .tooltip(view.t("mosh.modal.tooltip_delete").into_owned())
                        .motion(motion)
                        .on_click(move |window, cx| {
                            del_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    MoshUiMsg::DeleteProfile(del_id.clone()),
                                ),
                                window,
                                cx,
                            );
                        }),
                )
                .child(
                    Button::new(
                        ("mosh-go", idx),
                        view.t("mosh.modal.btn_connect").into_owned(),
                        ct,
                    )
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

fn render_field(
    label: &str,
    field: MoshDraftField,
    placeholder: &str,
    ui_state: &MoshUiState,
    view: &WorkspaceRenderView<'_>,
    motion: pawsh_ui::MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let state = ui_state.draft.field_state(field);
    let focused = ui_state.focused_field == Some(field);
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(label.to_string()),
        )
        .child(
            TextInput::new(field.element_id(), state.text().to_string(), ct)
                .selection(state.selection_anchor(), state.cursor())
                .placeholder(placeholder.to_string())
                .focused(focused)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(move |window, cx| {
                    focus_sink(
                        HostAction::plugin_message(PLUGIN_ID, MoshUiMsg::FocusField(field)),
                        window,
                        cx,
                    );
                })
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            MoshUiMsg::SetFieldSelection {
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
        .into_any_element()
}
