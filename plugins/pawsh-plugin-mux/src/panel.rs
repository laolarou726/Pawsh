//! Bilingual GPUI 0.3 Multiplexer Control Panel Z5 modal (`OverlayId("pawsh.mux.panel")`)
//! and Preferences tab (`TAB_MUX = "mux"`).

use crate::PLUGIN_ID;
use crate::i18n::MuxKey;
use crate::plugin::MuxSessionRuntimeInfo;
use crate::transport::{MuxMode, MuxPluginConfig};
use crate::ui_plugin::{MuxDraftField, MuxUiMsg, MuxUiState};
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Banner, Button, ButtonVariant, Card, ControlSize, Divider, Modal, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, TextInput, ToggleRow, Tone,
    labeled_input,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Renders the interactive bilingual Multiplexer Control Panel Z5 modal.
pub fn render_mux_panel_modal(
    active_sessions: &[MuxSessionRuntimeInfo],
    ui_state: &MuxUiState,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let draft = &ui_state.draft;

    let card_w = 560.0_f32;
    let max_h = 640.0_f32;

    let mode_idx = MuxMode::ALL
        .iter()
        .position(|&m| m == draft.mode)
        .unwrap_or(0);
    let mode_sink = Rc::clone(sink);
    let mode_seg = SegmentedControl::new(
        "mux-panel-mode",
        vec![
            SegmentedItem::new(view.msg(MuxKey::PanelTabTmux)),
            SegmentedItem::new(view.msg(MuxKey::PanelTabDaemon)),
        ],
        mode_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, window, cx| {
        if let Some(&mode) = MuxMode::ALL.get(idx) {
            mode_sink(ACTIONS.message(MuxUiMsg::SetMode(mode)), window, cx);
        }
    });

    // Active sessions list
    let mut active_sec = div().flex().flex_col().gap(ui_rem(6.0)).child(
        SectionHeader::new(view.msg(MuxKey::PanelSecActiveSessions), ct)
            .trailing(active_sessions.len().to_string()),
    );
    if active_sessions.is_empty() {
        active_sec = active_sec.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(MuxKey::PanelNoActive)),
        );
    } else {
        let mut rows = div().flex().flex_col().gap(ui_rem(4.0));
        for (idx, sess) in active_sessions.iter().enumerate() {
            let detail = match sess.mode {
                MuxMode::TmuxCc => view.fmt(MuxKey::panel_info_windows_panes(
                    sess.window_count,
                    sess.pane_count,
                )),
                MuxMode::PawshMux => view.fmt(MuxKey::panel_info_clients(sess.attached_clients)),
            };
            rows = rows.child(
                div()
                    .id(("mux-active-row", idx))
                    .px(ui_rem(10.0))
                    .py(ui_rem(7.0))
                    .rounded(ui_rem(ct.radius_sm))
                    .bg(theme.control_bg)
                    .border_1()
                    .border_color(ct.border_subtle)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(ui_rem(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(ui_rem(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(ui_rem(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(sess.mux_session_name.clone()),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(ui_rem(11.0))
                                    .text_color(theme.text_muted)
                                    .child(view.msg(sess.mode.message_key())),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(ui_rem(11.0))
                            .text_color(theme.text_muted)
                            .child(detail),
                    ),
            );
        }
        active_sec = active_sec.child(rows);
    }

    // Attach form
    let sec_title = match draft.mode {
        MuxMode::TmuxCc => view.msg(MuxKey::PanelSecTmuxAttach),
        MuxMode::PawshMux => view.msg(MuxKey::PanelSecDaemonAttach),
    };
    let mut form = div()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(SectionHeader::new(sec_title, ct))
        .child(render_field(
            view.msg(MuxKey::PanelFieldSession),
            MuxDraftField::SessionName,
            view.msg(MuxKey::PanelPlaceholderSession),
            ui_state,
            view,
            motion,
            sink,
        ));

    match draft.mode {
        MuxMode::TmuxCc => {
            form = form.child(render_field(
                view.msg(MuxKey::PanelFieldSshHost),
                MuxDraftField::SshHost,
                view.msg(MuxKey::PanelPlaceholderSshHost),
                ui_state,
                view,
                motion,
                sink,
            ));
        }
        MuxMode::PawshMux => {
            #[cfg(unix)]
            let endpoint_el = render_file_field(
                view.msg(MuxKey::PanelFieldEndpoint),
                MuxDraftField::Endpoint,
                view.msg(MuxKey::PanelPlaceholderEndpoint),
                ui_state,
                view,
                motion,
                sink,
            );
            #[cfg(not(unix))]
            let endpoint_el = render_field(
                view.msg(MuxKey::PanelFieldEndpoint),
                MuxDraftField::Endpoint,
                view.msg(MuxKey::PanelPlaceholderEndpoint),
                ui_state,
                view,
                motion,
                sink,
            );
            form = form.child(endpoint_el);
        }
    }

    if let Some(ref err_key) = draft.validation_error {
        form = form.child(
            Banner::new("mux-panel-err", view.tr_dyn(err_key), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    let close_sink = Rc::clone(sink);
    let detach_sink = Rc::clone(sink);
    let attach_sink = Rc::clone(sink);
    let dismiss_sink = Rc::clone(sink);
    let attach_label = match draft.mode {
        MuxMode::TmuxCc => view.msg(MuxKey::PanelBtnAttachTmux),
        MuxMode::PawshMux => view.msg(MuxKey::PanelBtnAttachMux),
    };

    let footer = div()
        .w_full()
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(ui_rem(6.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(ui_rem(6.0))
                .child(
                    Button::new("mux-panel-detach", view.msg(MuxKey::PanelBtnDetach), ct)
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            detach_sink(ACTIONS.message(MuxUiMsg::DetachActive), window, cx);
                        }),
                )
                .child(
                    Button::new("mux-panel-close", view.msg(CoreKey::CommonClose), ct)
                        .variant(ButtonVariant::Subtle)
                        .size(ControlSize::Sm)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            close_sink(ACTIONS.message(MuxUiMsg::ClosePanel), window, cx);
                        }),
                )
                .child(
                    Button::new("mux-panel-attach", attach_label, ct)
                        .variant(ButtonVariant::Primary)
                        .size(ControlSize::Sm)
                        .icon(IconName::LayoutGrid)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            attach_sink(ACTIONS.message(MuxUiMsg::AttachDraft), window, cx);
                        }),
                ),
        );

    Modal::new("mux-control-panel", ct)
        .width(card_w)
        .max_height(max_h)
        .scrollable(true)
        .title(view.msg(MuxKey::PanelTitle))
        .icon(IconName::LayoutGrid)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .footer(footer)
        .motion(motion)
        .on_dismiss(move |window, cx| {
            dismiss_sink(ACTIONS.message(MuxUiMsg::ClosePanel), window, cx);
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

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(view.msg(MuxKey::SettingsSecTmux), ct))
                .child(
                    SettingsGroup::new(ct)
                        .motion(motion)
                        .child(
                            SettingRow::new(
                                "mux-tmux-binary-row",
                                view.msg(MuxKey::SettingsTmuxBinaryTitle),
                                ct,
                            )
                            .control(
                                div()
                                    .max_w(ui_rem(220.0))
                                    .font_family("monospace")
                                    .text_size(ui_rem(11.5))
                                    .text_color(theme.text_muted)
                                    .truncate()
                                    .child(config.tmux_binary.clone()),
                            )
                            .motion(motion),
                        )
                        .child(
                            ToggleRow::new(
                                "mux-sync-layout-toggle",
                                view.msg(MuxKey::SettingsSyncLayoutTitle),
                                config.native_layout_sync,
                                ct,
                            )
                            .motion(motion)
                            .on_toggle(move |window, cx| {
                                sync_sink(
                                    ACTIONS.message(MuxUiMsg::ToggleNativeLayoutSync),
                                    window,
                                    cx,
                                );
                            }),
                        ),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(6.0))
                .child(SectionHeader::new(view.msg(MuxKey::SettingsSecDaemon), ct))
                .child(
                    SettingsGroup::new(ct)
                        .motion(motion)
                        .child(
                            SettingRow::new(
                                "mux-scrollback-row",
                                view.msg(MuxKey::SettingsScrollbackTitle),
                                ct,
                            )
                            .control(
                                div()
                                    .font_family("monospace")
                                    .text_size(ui_rem(11.5))
                                    .text_color(theme.text_muted)
                                    .child(view.fmt(MuxKey::settings_scrollback_kb(
                                        config.scrollback_bytes / 1024,
                                    ))),
                            )
                            .motion(motion),
                        )
                        .child(
                            SettingRow::new(
                                "mux-saved-profiles-row",
                                view.fmt(MuxKey::settings_saved_profiles(
                                    config.saved_profiles.len(),
                                )),
                                ct,
                            )
                            .control(
                                Button::new(
                                    "mux-settings-open-panel",
                                    view.msg(MuxKey::SettingsOpenPanel),
                                    ct,
                                )
                                .variant(ButtonVariant::Subtle)
                                .size(ControlSize::Sm)
                                .icon(IconName::LayoutGrid)
                                .motion(motion)
                                .on_click(move |window, cx| {
                                    open_sink(
                                        ACTIONS.message(MuxUiMsg::OpenPanel(None)),
                                        window,
                                        cx,
                                    );
                                }),
                            )
                            .motion(motion),
                        ),
                ),
        )
        .into_any_element()
}

#[cfg(unix)]
fn render_file_field(
    label: SharedString,
    field: MuxDraftField,
    placeholder: SharedString,
    ui_state: &MuxUiState,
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
            focus_sink(ACTIONS.message(MuxUiMsg::FocusField(field)), window, cx);
        })
        .on_selection_change(move |anchor, cursor, window, cx| {
            sel_sink(
                ACTIONS.message(MuxUiMsg::SetFieldSelection {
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
                ACTIONS.message(MuxUiMsg::SetFieldText {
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

    pawsh_ui::labeled_field(label, input_row, ct).into_any_element()
}

fn render_field(
    label: SharedString,
    field: MuxDraftField,
    placeholder: SharedString,
    ui_state: &MuxUiState,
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
                focus_sink(ACTIONS.message(MuxUiMsg::FocusField(field)), window, cx);
            })
            .on_selection_change(move |anchor, cursor, window, cx| {
                sel_sink(
                    ACTIONS.message(MuxUiMsg::SetFieldSelection {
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
