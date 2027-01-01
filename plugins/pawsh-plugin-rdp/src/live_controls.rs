//! Protocol-specific `[LIVE]` RDP controls rendered inside `DesktopPaneView`'s 300px
//! slide-over live settings drawer via `UiPlugin::render_desktop_session_controls`.

use crate::PLUGIN_ID;
use crate::config::{
    DPI_SCALE_PRESETS, EXTRA_AUDIO_MUTED, EXTRA_DPI_SCALE_PERCENT, EXTRA_KEYBOARD_MODE,
    EXTRA_PASSTHROUGH_SUPER, EXTRA_RECONNECT_POLICY, EXTRA_SERVER_CURSOR,
    EXTRA_SUPPRESS_WHEN_HIDDEN, RdpKeyboardMode, RdpReconnectPolicy,
};
use crate::i18n::RdpKey;
use crate::rdp::session::RdpSessionDiagnostics;
use crate::ui_plugin::{
    RdpUiMsg, live_extra_bool, live_extra_dpi, live_extra_keyboard, live_extra_reconnect,
};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, Styled, div, px};
use pawsh_core::{DesktopLiveSettings, DesktopTelemetry, SessionId};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Chip, ControlSize, SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup,
    ToggleRow,
};
use pawsh_ui::{HostActionSink, WorkspaceRenderView, ui_rem};
use std::rc::Rc;

/// Renders RDP-specific live settings and negotiated session diagnostics inside the desktop drawer.
pub fn render_rdp_live_controls(
    session_id: SessionId,
    live: &DesktopLiveSettings,
    telemetry: &DesktopTelemetry,
    diag: Option<&RdpSessionDiagnostics>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let kb_mode = live_extra_keyboard(live);
    let dpi_scale = live_extra_dpi(live);
    let super_pass = live_extra_bool(live, EXTRA_PASSTHROUGH_SUPER, live.capture_all_keys);
    let server_cursor = live_extra_bool(live, EXTRA_SERVER_CURSOR, true);
    let suppress_hidden = live_extra_bool(live, EXTRA_SUPPRESS_WHEN_HIDDEN, true);
    let audio_muted = live_extra_bool(live, EXTRA_AUDIO_MUTED, false);
    let reconnect_policy = live_extra_reconnect(live);
    let disp_ready = diag.is_some_and(|d| d.disp_ready);

    // Keyboard mode [LIVE]
    let mut kb_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, k) in RdpKeyboardMode::ALL.iter().enumerate() {
        let kb_base = live.clone();
        let kb_sink = Rc::clone(sink);
        let next = *k;
        kb_seg = kb_seg.child(
            Chip::new(("rdp-live-kb", idx), view.msg(k.message_key()), ct)
                .active(kb_mode == next)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    kb_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::PatchLiveExtra {
                                session_id,
                                base: kb_base.clone(),
                                key: EXTRA_KEYBOARD_MODE,
                                value: serde_json::Value::String(next.as_str().to_string()),
                            },
                        ),
                        w,
                        cx,
                    );
                }),
        );
    }

    // DPI scale [LIVE via DISP]
    let mut dpi_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, &dpi) in DPI_SCALE_PRESETS.iter().enumerate() {
        let dpi_base = live.clone();
        let dpi_sink = Rc::clone(sink);
        dpi_seg = dpi_seg.child(
            Chip::new(("rdp-live-dpi", idx), format!("{dpi}%"), ct)
                .active(dpi_scale == dpi)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    dpi_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::PatchLiveExtra {
                                session_id,
                                base: dpi_base.clone(),
                                key: EXTRA_DPI_SCALE_PERCENT,
                                value: serde_json::Value::Number(serde_json::Number::from(dpi)),
                            },
                        ),
                        w,
                        cx,
                    );
                }),
        );
    }

    // Reconnect policy [LIVE]
    let rec_base = live.clone();
    let rec_sink = Rc::clone(sink);
    let rec_seg = SegmentedControl::new(
        "rdp-live-reconnect",
        RdpReconnectPolicy::ALL
            .iter()
            .map(|r| SegmentedItem::new(view.msg(r.message_key())))
            .collect(),
        reconnect_policy.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        let next = RdpReconnectPolicy::from_index(idx);
        rec_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::PatchLiveExtra {
                    session_id,
                    base: rec_base.clone(),
                    key: EXTRA_RECONNECT_POLICY,
                    value: serde_json::Value::String(next.as_str().to_string()),
                },
            ),
            w,
            cx,
        );
    });

    let super_base = live.clone();
    let super_sink = Rc::clone(sink);
    let cur_base = live.clone();
    let cur_sink = Rc::clone(sink);
    let hid_base = live.clone();
    let hid_sink = Rc::clone(sink);
    let mute_base = live.clone();
    let mute_sink = Rc::clone(sink);

    let mut dpi_row = SettingRow::new("rdp-live-dpi-row", view.msg(RdpKey::LiveDpiScale), ct)
        .stacked(true)
        .control(dpi_seg)
        .motion(motion);
    if !disp_ready {
        dpi_row = dpi_row.subtitle(view.msg(RdpKey::LiveDpiUnavailable));
    }

    // Compact 2-column key-value diagnostics block
    let theme = view.theme;
    let kv_row = |label: gpui_kit::SharedString, value: gpui_kit::SharedString, accent_color| {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .text_size(ui_rem(11.0))
            .child(div().text_color(theme.text_muted).child(label))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(accent_color)
                    .truncate()
                    .child(value),
            )
    };
    let mut diag_rows = div()
        .w_full()
        .px(ui_rem(10.0))
        .py(ui_rem(8.0))
        .rounded(ui_rem(ct.radius_sm))
        .bg(theme.control_bg)
        .border_1()
        .border_color(ct.border_subtle)
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(kv_row(
            view.msg(RdpKey::DialogFieldGraphics),
            telemetry.active_encoding.clone().into(),
            theme.text,
        ))
        .child(kv_row(
            view.msg(RdpKey::DialogFieldSecurity),
            telemetry.security_label.clone().into(),
            if telemetry.encrypted {
                theme.text
            } else {
                theme.warning
            },
        ));

    if let Some(d) = diag {
        let mut route_parts: Vec<String> = Vec::new();
        if let Some(ref tunnel_badge) = d.via_ssh_badge {
            route_parts.push(tunnel_badge.clone());
        }
        if let Some(ref gw_badge) = d.gateway_badge {
            route_parts.push(gw_badge.clone());
        }
        if !route_parts.is_empty() {
            diag_rows = diag_rows.child(kv_row(
                view.msg(RdpKey::DialogFieldViaSsh),
                route_parts.join(" · ").into(),
                theme.text,
            ));
        }

        let mut caps: Vec<String> = Vec::new();
        if d.egfx_active {
            caps.push(view.msg(RdpKey::LiveEgfxActive).to_string());
        }
        if d.disp_ready {
            caps.push(view.msg(RdpKey::LiveDispReady).to_string());
        }
        if d.cliprdr_ready {
            caps.push(view.msg(RdpKey::LiveClipReady).to_string());
        }
        if d.rdpsnd_ready {
            caps.push(view.msg(RdpKey::LiveAudioReady).to_string());
        }
        if d.audio_muted {
            caps.push(view.msg(RdpKey::LiveAudioMutedBadge).to_string());
        }
        if d.rdpdr_ready {
            caps.push(view.msg(RdpKey::LiveDriveReady).to_string());
        }
        if !caps.is_empty() {
            diag_rows = diag_rows.child(kv_row(
                view.msg(RdpKey::LiveSessionDiag),
                caps.join(" · ").into(),
                theme.text_muted,
            ));
        }
    }

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(SectionHeader::new(view.msg(RdpKey::LiveSecRdp), ct))
        .child(
            SettingsGroup::new(ct)
                .motion(motion)
                .child(
                    SettingRow::new("rdp-live-kb-row", view.msg(RdpKey::DialogFieldKeyboard), ct)
                        .stacked(true)
                        .control(kb_seg)
                        .motion(motion),
                )
                .child(dpi_row)
                .child(
                    ToggleRow::new(
                        "rdp-live-super",
                        view.msg(RdpKey::LiveSuperPassthrough),
                        super_pass,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        super_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                RdpUiMsg::PatchLiveExtra {
                                    session_id,
                                    base: super_base.clone(),
                                    key: EXTRA_PASSTHROUGH_SUPER,
                                    value: serde_json::Value::Bool(!super_pass),
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "rdp-live-cursor",
                        view.msg(RdpKey::LiveServerCursor),
                        server_cursor,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        cur_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                RdpUiMsg::PatchLiveExtra {
                                    session_id,
                                    base: cur_base.clone(),
                                    key: EXTRA_SERVER_CURSOR,
                                    value: serde_json::Value::Bool(!server_cursor),
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "rdp-live-suppress",
                        view.msg(RdpKey::LiveSuppressHidden),
                        suppress_hidden,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        hid_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                RdpUiMsg::PatchLiveExtra {
                                    session_id,
                                    base: hid_base.clone(),
                                    key: EXTRA_SUPPRESS_WHEN_HIDDEN,
                                    value: serde_json::Value::Bool(!suppress_hidden),
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    ToggleRow::new(
                        "rdp-live-audio-mute",
                        view.msg(RdpKey::LiveAudioMuted),
                        audio_muted,
                        ct,
                    )
                    .motion(motion)
                    .on_toggle(move |w, cx| {
                        mute_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                RdpUiMsg::PatchLiveExtra {
                                    session_id,
                                    base: mute_base.clone(),
                                    key: EXTRA_AUDIO_MUTED,
                                    value: serde_json::Value::Bool(!audio_muted),
                                },
                            ),
                            w,
                            cx,
                        );
                    }),
                )
                .child(
                    SettingRow::new(
                        "rdp-live-rec-row",
                        view.msg(RdpKey::LiveReconnectPolicy),
                        ct,
                    )
                    .stacked(true)
                    .control(rec_seg)
                    .motion(motion),
                ),
        )
        .child(SectionHeader::new(view.msg(RdpKey::LiveSessionDiag), ct))
        .child(diag_rows)
        .into_any_element()
}
