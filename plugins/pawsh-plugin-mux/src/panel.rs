//! Bilingual GPUI 0.3 Multiplexer Control Panel Z5 modal (`OverlayId("pawsh.mux.panel")`)
//! and Preferences tab (`TAB_MUX = "mux"`).

use crate::PLUGIN_ID;
use crate::plugin::MuxSessionRuntimeInfo;
use crate::transport::{MuxMode, MuxPluginConfig};
use crate::ui_plugin::{MuxDraftField, MuxUiMsg, MuxUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Styled, div, px,
};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, Modal, SectionHeader,
    SegmentedControl, SegmentedItem, StatusDot, TextInput, ToggleRow, Tone,
};
use pawsh_ui::{GlassTokens, HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the interactive bilingual Multiplexer Control Panel Z5 modal.
pub fn render_mux_panel_modal(
    active_sessions: &[MuxSessionRuntimeInfo],
    ui_state: &MuxUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let glass = GlassTokens::from_theme(theme);
    let motion = view.effective_motion();
    let draft = &ui_state.draft;

    let vw = f32::from(view.viewport_size.width);
    let vh = f32::from(view.viewport_size.height);
    let card_w = if vw.is_finite() && vw > 0.0 {
        (vw - 32.0).clamp(340.0, 560.0)
    } else {
        540.0
    };
    let max_h = if vh.is_finite() && vh > 0.0 {
        (vh - 48.0).max(280.0)
    } else {
        640.0
    };

    let mode_idx = MuxMode::ALL
        .iter()
        .position(|&m| m == draft.mode)
        .unwrap_or(0);
    let mode_sink = Rc::clone(sink);
    let mode_seg = SegmentedControl::new(
        "mux-panel-mode",
        vec![
            SegmentedItem::new(view.t("mux.panel.tab_tmux").into_owned()),
            SegmentedItem::new(view.t("mux.panel.tab_daemon").into_owned()),
        ],
        mode_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&mode) = MuxMode::ALL.get(idx) {
            mode_sink(
                HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::SetMode(mode)),
                window,
                cx,
            );
        }
    });

    // Active sessions list
    let mut active_sec = div().flex().flex_col().gap(px(6.0)).child(
        SectionHeader::new(view.t("mux.panel.sec_active_sessions").into_owned(), ct)
            .trailing(active_sessions.len().to_string()),
    );
    if active_sessions.is_empty() {
        active_sec = active_sec.child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.t("mux.panel.no_active").into_owned()),
        );
    } else {
        let mut rows = div().flex().flex_col().gap(px(4.0));
        for (idx, sess) in active_sessions.iter().enumerate() {
            let detail = match sess.mode {
                MuxMode::TmuxCc => {
                    let w = sess.window_count.to_string();
                    let p = sess.pane_count.to_string();
                    view.t_args(
                        "mux.panel.info_windows_panes",
                        &[("windows", &w), ("panes", &p)],
                    )
                }
                MuxMode::PawshMux => {
                    let c = sess.attached_clients.to_string();
                    view.t_args("mux.panel.info_clients", &[("clients", &c)])
                }
            };
            rows = rows.child(
                div()
                    .id(("mux-active-row", idx))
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
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(StatusDot::from_tone(Tone::Success, ct).size(6.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .child(sess.mux_session_name.clone()),
                            )
                            .child(
                                Badge::new(view.t(sess.mode.i18n_key()).into_owned(), ct)
                                    .tone(Tone::Accent),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(theme.text_muted)
                            .child(detail),
                    ),
            );
        }
        active_sec = active_sec.child(rows);
    }

    // Attach form
    let sec_title = match draft.mode {
        MuxMode::TmuxCc => view.t("mux.panel.sec_tmux_attach").into_owned(),
        MuxMode::PawshMux => view.t("mux.panel.sec_daemon_attach").into_owned(),
    };
    let mut form = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(SectionHeader::new(sec_title, ct))
        .child(render_field(
            &view.t("mux.panel.field_session"),
            MuxDraftField::SessionName,
            &view.t("mux.panel.placeholder_session"),
            ui_state,
            view,
            motion,
            sink,
        ));

    match draft.mode {
        MuxMode::TmuxCc => {
            form = form.child(render_field(
                &view.t("mux.panel.field_ssh_host"),
                MuxDraftField::SshHost,
                &view.t("mux.panel.placeholder_ssh_host"),
                ui_state,
                view,
                motion,
                sink,
            ));
        }
        MuxMode::PawshMux => {
            form = form.child(render_field(
                &view.t("mux.panel.field_endpoint"),
                MuxDraftField::Endpoint,
                &view.t("mux.panel.placeholder_endpoint"),
                ui_state,
                view,
                motion,
                sink,
            ));
        }
    }

    if let Some(ref err_key) = draft.validation_error {
        form = form.child(
            Banner::new("mux-panel-err", view.t(err_key).into_owned(), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    let close_sink = Rc::clone(sink);
    let detach_sink = Rc::clone(sink);
    let attach_sink = Rc::clone(sink);
    let dismiss_sink = Rc::clone(sink);
    let attach_label = match draft.mode {
        MuxMode::TmuxCc => view.t("mux.panel.btn_attach_tmux").into_owned(),
        MuxMode::PawshMux => view.t("mux.panel.btn_attach_mux").into_owned(),
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .child(view.t("mux.panel.footer_hint").into_owned()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    Button::new(
                        "mux-panel-detach",
                        view.t("mux.panel.btn_detach").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        detach_sink(
                            HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::DetachActive),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new(
                        "mux-panel-close",
                        view.t("mux.panel.btn_close").into_owned(),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |window, cx| {
                        close_sink(
                            HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::ClosePanel),
                            window,
                            cx,
                        );
                    }),
                )
                .child(
                    Button::new("mux-panel-attach", attach_label, ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::Layers)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            attach_sink(
                                HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::AttachDraft),
                                window,
                                cx,
                            );
                        }),
                ),
        );

    Modal::new("mux-control-panel", ct)
        .width(card_w)
        .max_height(max_h)
        .scrollable(true)
        .title(view.t("mux.panel.title").into_owned())
        .subtitle(view.t("mux.panel.subtitle").into_owned())
        .icon(IconName::Layers)
        .close_icon(IconName::Close)
        .close_tooltip(view.t("mux.panel.tooltip_close").into_owned())
        .footer(footer)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::ClosePanel),
                window,
                cx,
            );
        })
        .child(mode_seg)
        .child(Card::new(ct).padding(12.0).motion(motion).child(form))
        .child(Divider::horizontal(ct))
        .child(active_sec)
        .into_any_element()
}

/// Renders the bilingual `Multiplexer` Preferences tab (`TAB_MUX`).
pub fn render_mux_settings_tab(
    config: &MuxPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let open_sink = Rc::clone(sink);
    let sync_sink = Rc::clone(sink);
    let scroll_kb = (config.scrollback_bytes / 1024).to_string();
    let saved_count = config.saved_profiles.len().to_string();

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(SectionHeader::new(
            view.t("mux.settings.sec_tmux").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct).padding(12.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text)
                                            .child(
                                                view.t("mux.settings.tmux_binary_title")
                                                    .into_owned(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme.text_muted)
                                            .child(
                                                view.t("mux.settings.tmux_binary_desc")
                                                    .into_owned(),
                                            ),
                                    ),
                            )
                            .child(Badge::new(config.tmux_binary.clone(), ct).tone(Tone::Neutral)),
                    )
                    .child(Divider::horizontal(ct))
                    .child(
                        ToggleRow::new(
                            "mux-sync-layout-toggle",
                            view.t("mux.settings.sync_layout_title").into_owned(),
                            config.native_layout_sync,
                            ct,
                        )
                        .subtitle(view.t("mux.settings.sync_layout_desc").into_owned())
                        .motion(motion)
                        .on_toggle(move |window, cx| {
                            sync_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    MuxUiMsg::ToggleNativeLayoutSync,
                                ),
                                window,
                                cx,
                            );
                        }),
                    ),
            ),
        )
        .child(SectionHeader::new(
            view.t("mux.settings.sec_daemon").into_owned(),
            ct,
        ))
        .child(
            Card::new(ct).padding(12.0).motion(motion).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text)
                                            .child(
                                                view.t("mux.settings.scrollback_title")
                                                    .into_owned(),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(theme.text_muted)
                                            .child(
                                                view.t("mux.settings.scrollback_desc").into_owned(),
                                            ),
                                    ),
                            )
                            .child(
                                Badge::new(
                                    view.t_args(
                                        "mux.settings.scrollback_kb",
                                        &[("kb", &scroll_kb)],
                                    ),
                                    ct,
                                )
                                .tone(Tone::Accent),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(theme.text_muted)
                                    .child(view.t_args(
                                        "mux.settings.saved_profiles",
                                        &[("count", &saved_count)],
                                    )),
                            )
                            .child(
                                Button::new(
                                    "mux-settings-open-panel",
                                    view.t("mux.settings.open_panel").into_owned(),
                                    ct,
                                )
                                .variant(ButtonVariant::Subtle)
                                .size(ControlSize::Sm)
                                .icon(IconName::Layers)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    open_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            MuxUiMsg::OpenPanel(None),
                                        ),
                                        window,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            ),
        )
        .into_any_element()
}

fn render_field(
    label: &str,
    field: MuxDraftField,
    placeholder: &str,
    ui_state: &MuxUiState,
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
                        HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::FocusField(field)),
                        window,
                        cx,
                    );
                })
                .on_selection_change(move |anchor, cursor, window, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            MuxUiMsg::SetFieldSelection {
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
