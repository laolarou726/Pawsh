//! Bilingual GPUI 0.3 Multiplexer Control Panel Z5 modal (`OverlayId("pawsh.mux.panel")`)
//! and Preferences tab (`TAB_MUX = "mux"`).

use crate::PLUGIN_ID;
use crate::i18n::MuxKey;
use crate::plugin::MuxSessionRuntimeInfo;
use crate::transport::{MuxMode, MuxPluginConfig};
use crate::ui_plugin::{MuxDraftField, MuxUiMsg, MuxUiState};
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Styled,
    div, px,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, ControlSize, Divider, Modal, SectionHeader,
    SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, StatusDot, TextInput, ToggleRow,
    Tone,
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
            mode_sink(
                HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::SetMode(mode)),
                window,
                cx,
            );
        }
    });

    // Active sessions list
    let mut active_sec = div().flex().flex_col().gap(px(6.0)).child(
        SectionHeader::new(view.msg(MuxKey::PanelSecActiveSessions), ct)
            .trailing(active_sessions.len().to_string()),
    );
    if active_sessions.is_empty() {
        active_sec = active_sec.child(
            div()
                .text_size(px(11.5))
                .text_color(theme.text_muted)
                .child(view.msg(MuxKey::PanelNoActive)),
        );
    } else {
        let mut rows = div().flex().flex_col().gap(px(4.0));
        for (idx, sess) in active_sessions.iter().enumerate() {
            let detail = match sess.mode {
                MuxMode::TmuxCc => {
                    view.fmt(MuxKey::panel_info_windows_panes(
                        sess.window_count,
                        sess.pane_count,
                    ))
                }
                MuxMode::PawshMux => view.fmt(MuxKey::panel_info_clients(sess.attached_clients)),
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
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(StatusDot::from_tone(Tone::Success, ct).size(6.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.text)
                                    .truncate()
                                    .child(sess.mux_session_name.clone()),
                            )
                            .child(
                                div().flex_shrink_0().child(
                                    Badge::new(view.msg(sess.mode.message_key()), ct)
                                        .tone(Tone::Accent),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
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
        MuxMode::TmuxCc => view.msg(MuxKey::PanelSecTmuxAttach),
        MuxMode::PawshMux => view.msg(MuxKey::PanelSecDaemonAttach),
    };
    let mut form = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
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
            form = form.child(render_field(
                view.msg(MuxKey::PanelFieldEndpoint),
                MuxDraftField::Endpoint,
                view.msg(MuxKey::PanelPlaceholderEndpoint),
                ui_state,
                view,
                motion,
                sink,
            ));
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
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(11.0))
                .text_color(theme.text_muted)
                .truncate()
                .child(view.msg(MuxKey::PanelFooterHint)),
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
                    Button::new("mux-panel-detach", view.msg(MuxKey::PanelBtnDetach), ct)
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
                    Button::new("mux-panel-close", view.msg(CoreKey::CommonClose), ct)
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
        .title(view.msg(MuxKey::PanelTitle))
        .icon(IconName::Layers)
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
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

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(12.0))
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
                    .control(Badge::new(config.tmux_binary.clone(), ct).tone(Tone::Neutral))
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
                            HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::ToggleNativeLayoutSync),
                            window,
                            cx,
                        );
                    }),
                ),
        )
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
                        Badge::new(
                            view.fmt(MuxKey::settings_scrollback_kb(
                                config.scrollback_bytes / 1024,
                            )),
                            ct,
                        )
                        .tone(Tone::Accent),
                    )
                    .motion(motion),
                )
                .child(
                    SettingRow::new(
                        "mux-saved-profiles-row",
                        view.fmt(MuxKey::settings_saved_profiles(config.saved_profiles.len())),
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
                        .icon(IconName::Layers)
                        .motion(motion)
                        .on_click(move |window, cx| {
                            open_sink(
                                HostAction::plugin_message(PLUGIN_ID, MuxUiMsg::OpenPanel(None)),
                                window,
                                cx,
                            );
                        }),
                    )
                    .motion(motion),
                ),
        )
        .into_any_element()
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
                .child(label),
        )
        .child(
            TextInput::new(field.element_id(), state.text().to_string(), ct)
                .selection(state.selection_anchor(), state.cursor())
                .placeholder(placeholder)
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
