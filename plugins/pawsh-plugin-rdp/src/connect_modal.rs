//! Bilingual Z5 RDP Connect & Saved Profiles Editor modal (`OVERLAY_RDP_CONNECT`).

use crate::PLUGIN_ID;
use crate::config::{
    DPI_SCALE_PRESETS, FPS_PRESETS, RdpAudioMode, RdpBulkCompression, RdpColorDepth,
    RdpGraphicsPipeline, RdpKeyboardMode, RdpNetworkPreset, RdpPluginConfig, RdpResolutionMode,
    RdpResolutionPreset, RdpSecurityProtocol, RdpTlsCertPolicy,
};
use crate::i18n::RdpKey;
use crate::ui_plugin::{RdpInputFocus, RdpProfileDraft, RdpUiMsg};
use gpui_kit::{
    AnyElement, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString, Styled,
    div,
};
use pawsh_core::{CoreKey, DesktopClipboardMode};
use pawsh_plugin_api::PluginActions;
use pawsh_ui::components::{
    Banner, Button, ButtonVariant, Checkbox, Chip, ControlSize, Divider, IconButton, ListRow,
    Modal, SecretInput, SectionHeader, SegmentedControl, SegmentedItem, TextEditState, TextInput,
    Tone, labeled_field, labeled_input,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, WorkspaceRenderView};
use std::rc::Rc;

const ACTIONS: PluginActions = PluginActions::new(PLUGIN_ID);

/// Renders the centered Z5 RDP Connection & Profile Manager modal.
pub fn render_rdp_connect_modal(
    config: &RdpPluginConfig,
    draft: &RdpProfileDraft,
    focused_input: Option<RdpInputFocus>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    render_rdp_connect_modal_with_notice(config, draft, focused_input, None, view, sink)
}

/// Renders the centered Z5 RDP Connection & Profile Manager modal with an optional
/// OS Keychain warning banner (surfaced when background gateway password storage fails).
pub fn render_rdp_connect_modal_with_notice(
    config: &RdpPluginConfig,
    draft: &RdpProfileDraft,
    focused_input: Option<RdpInputFocus>,
    gateway_keychain_error: Option<&str>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let card_w = 640.0_f32;
    let modal_max_h = 700.0_f32;

    // --- Security & TLS policy controls ---
    let mut sec_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, s) in RdpSecurityProtocol::ALL.iter().enumerate() {
        let sec_sink = Rc::clone(sink);
        let proto = *s;
        sec_seg = sec_seg.child(
            Chip::new(("rdp-draft-security", idx), view.msg(s.message_key()), ct)
                .active(draft.security_protocol == proto)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    sec_sink(ACTIONS.message(RdpUiMsg::SetDraftSecurity(proto)), w, cx);
                }),
        );
    }

    let cert_sink = Rc::clone(sink);
    let cert_seg = SegmentedControl::new(
        "rdp-draft-cert",
        RdpTlsCertPolicy::ALL
            .iter()
            .map(|p| SegmentedItem::new(view.msg(p.message_key())))
            .collect(),
        draft.tls_cert_policy.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        cert_sink(
            ACTIONS.message(RdpUiMsg::SetDraftCertPolicy(RdpTlsCertPolicy::from_index(
                idx,
            ))),
            w,
            cx,
        );
    });

    // --- Display segmented controls ---
    let res_idx = match draft.resolution_mode {
        RdpResolutionMode::DynamicResize => 0,
        RdpResolutionMode::Preset {
            preset: RdpResolutionPreset::Hd720,
        } => 1,
        RdpResolutionMode::Preset {
            preset: RdpResolutionPreset::Fhd1080,
        } => 2,
        RdpResolutionMode::Preset {
            preset: RdpResolutionPreset::Qhd1440,
        } => 3,
        RdpResolutionMode::Preset { .. } | RdpResolutionMode::Custom { .. } => 4,
    };
    let mut res_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    let res_options: [(usize, SharedString, RdpUiMsg); 5] = [
        (
            0,
            view.msg(RdpKey::ResDynamic),
            RdpUiMsg::SetDraftResolutionDynamic,
        ),
        (
            1,
            SharedString::new_static("1280×720"),
            RdpUiMsg::SetDraftResolutionPreset(RdpResolutionPreset::Hd720),
        ),
        (
            2,
            SharedString::new_static("1920×1080"),
            RdpUiMsg::SetDraftResolutionPreset(RdpResolutionPreset::Fhd1080),
        ),
        (
            3,
            SharedString::new_static("2560×1440"),
            RdpUiMsg::SetDraftResolutionPreset(RdpResolutionPreset::Qhd1440),
        ),
        (
            4,
            view.msg(RdpKey::ResCustom),
            RdpUiMsg::SetDraftResolutionCustom,
        ),
    ];
    for (idx, label, msg) in res_options {
        let res_sink = Rc::clone(sink);
        res_seg = res_seg.child(
            Chip::new(("rdp-draft-resolution", idx), label, ct)
                .active(res_idx == idx)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    res_sink(ACTIONS.message(msg.clone()), w, cx);
                }),
        );
    }

    // --- Multi-Monitor Layout selector ---
    let monitor_labels: [RdpKey; 4] = [
        RdpKey::MonitorSingle,
        RdpKey::MonitorDualHorizontal,
        RdpKey::MonitorDualVertical,
        RdpKey::MonitorCustom,
    ];
    let mut monitor_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, key) in monitor_labels.iter().enumerate() {
        let mon_sink = Rc::clone(sink);
        monitor_seg = monitor_seg.child(
            Chip::new(("rdp-draft-monitor", idx), view.msg(*key), ct)
                .active(draft.monitor_layout.index() == idx)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    mon_sink(ACTIONS.message(RdpUiMsg::SetDraftMonitorLayout(idx)), w, cx);
                }),
        );
    }

    let dpi_idx = DPI_SCALE_PRESETS
        .iter()
        .position(|&d| d == draft.dpi_scale_percent)
        .unwrap_or(0);
    let dpi_sink = Rc::clone(sink);
    let dpi_seg = SegmentedControl::new(
        "rdp-draft-dpi",
        DPI_SCALE_PRESETS
            .iter()
            .map(|&d| SegmentedItem::new(format!("{d}%")))
            .collect(),
        dpi_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        if let Some(&dpi) = DPI_SCALE_PRESETS.get(idx) {
            dpi_sink(ACTIONS.message(RdpUiMsg::SetDraftDpiScale(dpi)), w, cx);
        }
    });

    let bpp_sink = Rc::clone(sink);
    let bpp_seg = SegmentedControl::new(
        "rdp-draft-bpp",
        RdpColorDepth::ALL
            .iter()
            .map(|d| SegmentedItem::new(d.label()))
            .collect(),
        draft.color_depth.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        bpp_sink(
            ACTIONS.message(RdpUiMsg::SetDraftColorDepth(RdpColorDepth::from_index(idx))),
            w,
            cx,
        );
    });

    // --- Performance & Codec controls ---
    let mut preset_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, p) in RdpNetworkPreset::ALL.iter().enumerate() {
        let preset_sink = Rc::clone(sink);
        let preset = *p;
        preset_seg = preset_seg.child(
            Chip::new(("rdp-draft-net-preset", idx), view.msg(p.message_key()), ct)
                .active(draft.network_preset == preset)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    preset_sink(
                        ACTIONS.message(RdpUiMsg::SetDraftNetworkPreset(preset)),
                        w,
                        cx,
                    );
                }),
        );
    }

    let mut gfx_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, g) in RdpGraphicsPipeline::ALL.iter().enumerate() {
        let gfx_sink = Rc::clone(sink);
        let gfx = *g;
        gfx_seg = gfx_seg.child(
            Chip::new(("rdp-draft-gfx", idx), view.msg(g.message_key()), ct)
                .active(draft.graphics_pipeline == gfx)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    gfx_sink(ACTIONS.message(RdpUiMsg::SetDraftGraphics(gfx)), w, cx);
                }),
        );
    }

    let mut comp_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, c) in RdpBulkCompression::ALL.iter().enumerate() {
        let comp_sink = Rc::clone(sink);
        let comp = *c;
        comp_seg = comp_seg.child(
            Chip::new(("rdp-draft-comp", idx), c.label(), ct)
                .active(draft.bulk_compression == comp)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    comp_sink(ACTIONS.message(RdpUiMsg::SetDraftCompression(comp)), w, cx);
                }),
        );
    }

    let fps_idx = FPS_PRESETS
        .iter()
        .position(|&f| f == draft.target_fps)
        .unwrap_or(2);
    let fps_sink = Rc::clone(sink);
    let fps_seg = SegmentedControl::new(
        "rdp-draft-fps",
        FPS_PRESETS
            .iter()
            .map(|&f| SegmentedItem::new(format!("{f} FPS")))
            .collect(),
        fps_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        if let Some(&fps) = FPS_PRESETS.get(idx) {
            fps_sink(ACTIONS.message(RdpUiMsg::SetDraftTargetFps(fps)), w, cx);
        }
    });

    // --- Input & Redirection controls ---
    let clip_idx = match draft.clipboard_mode {
        DesktopClipboardMode::Bidirectional => 0,
        DesktopClipboardMode::LocalToRemote => 1,
        DesktopClipboardMode::RemoteToLocal => 2,
        DesktopClipboardMode::Disabled => 3,
    };
    let clip_sink = Rc::clone(sink);
    let clip_seg = SegmentedControl::new(
        "rdp-draft-clip",
        vec![
            SegmentedItem::new(view.msg(RdpKey::ClipBoth)),
            SegmentedItem::new(view.msg(RdpKey::ClipSend)),
            SegmentedItem::new(view.msg(RdpKey::ClipRecv)),
            SegmentedItem::new(view.msg(RdpKey::ClipOff)),
        ],
        clip_idx,
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        let mode = match idx {
            1 => DesktopClipboardMode::LocalToRemote,
            2 => DesktopClipboardMode::RemoteToLocal,
            3 => DesktopClipboardMode::Disabled,
            _ => DesktopClipboardMode::Bidirectional,
        };
        clip_sink(ACTIONS.message(RdpUiMsg::SetDraftClipboard(mode)), w, cx);
    });

    let audio_sink = Rc::clone(sink);
    let audio_seg = SegmentedControl::new(
        "rdp-draft-audio",
        RdpAudioMode::ALL
            .iter()
            .map(|a| SegmentedItem::new(view.msg(a.message_key())))
            .collect(),
        draft.audio_mode.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        audio_sink(
            ACTIONS.message(RdpUiMsg::SetDraftAudio(RdpAudioMode::from_index(idx))),
            w,
            cx,
        );
    });

    let kb_sink = Rc::clone(sink);
    let kb_seg = SegmentedControl::new(
        "rdp-draft-kb",
        RdpKeyboardMode::ALL
            .iter()
            .map(|k| SegmentedItem::new(view.msg(k.message_key())))
            .collect(),
        draft.keyboard_mode.index(),
        ct,
    )
    .size(ControlSize::Xs)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        kb_sink(
            ACTIONS.message(RdpUiMsg::SetDraftKeyboard(RdpKeyboardMode::from_index(idx))),
            w,
            cx,
        );
    });

    // --- Saved profiles list ---
    let mut saved_col = div().w_full().flex().flex_col().gap(ui_rem(4.0));
    if config.profiles.is_empty() {
        saved_col = saved_col.child(
            div()
                .text_size(ui_rem(11.5))
                .text_color(ct.text_muted)
                .child(view.msg(RdpKey::DialogNoSaved)),
        );
    } else {
        for (idx, profile) in config.profiles.iter().enumerate() {
            let p_conn = profile.clone();
            let p_edit = profile.id.clone();
            let p_del = profile.id.clone();
            let c_sink = Rc::clone(sink);
            let e_sink = Rc::clone(sink);
            let d_sink = Rc::clone(sink);

            let is_row_editing = draft.editing_id.as_deref() == Some(profile.id.as_str());
            saved_col = saved_col.child(
                ListRow::new(("rdp-saved-row", idx), profile.display_name(), ct)
                    .subtitle(profile.display_subtitle())
                    .icon(IconName::Monitor.asset_path())
                    .selected(is_row_editing)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        c_sink(
                            ACTIONS.message(RdpUiMsg::ConnectProfile(Box::new(p_conn.clone()))),
                            w,
                            cx,
                        );
                    })
                    .trailing({
                        let mut trailing = div()
                            .flex()
                            .items_center()
                            .gap(ui_rem(4.0))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
                        let mut meta_parts: Vec<String> = Vec::new();
                        if let Some(ref ssh_id) = profile.via_ssh_host_id {
                            meta_parts.push(
                                crate::via_ssh::saved_row_via_ssh_badge(ssh_id, view).to_string(),
                            );
                        }
                        if profile.gateway.enabled {
                            meta_parts.push(view.msg(RdpKey::DialogGatewayBadge).to_string());
                        }
                        if profile.security_protocol != RdpSecurityProtocol::Auto {
                            meta_parts.push(
                                view.msg(profile.security_protocol.message_key())
                                    .to_string(),
                            );
                        }
                        if !meta_parts.is_empty() {
                            trailing = trailing.child(
                                div()
                                    .text_size(ui_rem(10.5))
                                    .text_color(ct.text_muted)
                                    .whitespace_nowrap()
                                    .child(meta_parts.join(" · ")),
                            );
                        }
                        trailing
                            .child(
                                IconButton::new(("rdp-edit-btn", idx), IconName::Edit, ct)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(13.0)
                                    .active(is_row_editing)
                                    .tooltip(view.msg(CoreKey::CommonEdit))
                                    .motion(motion)
                                    .on_click(move |w, cx| {
                                        cx.stop_propagation();
                                        e_sink(
                                            ACTIONS.message(RdpUiMsg::EditProfile(p_edit.clone())),
                                            w,
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                IconButton::new(("rdp-del-btn", idx), IconName::Trash, ct)
                                    .variant(ButtonVariant::Ghost)
                                    .danger_hover(true)
                                    .box_size(22.0)
                                    .icon_size(13.0)
                                    .tooltip(view.msg(CoreKey::CommonDelete))
                                    .motion(motion)
                                    .on_click(move |w, cx| {
                                        cx.stop_propagation();
                                        d_sink(
                                            ACTIONS.message(RdpUiMsg::DeleteProfile(p_del.clone())),
                                            w,
                                            cx,
                                        );
                                    }),
                            )
                    }),
            );
        }
    }

    // --- Modal assembly ---
    let editing_profile_id = draft.editing_id.clone();
    let is_editing = editing_profile_id.is_some();
    let editing_subtitle = editing_profile_id.as_deref().map(|id| {
        config.profiles.iter().find(|p| p.id == id).map_or_else(
            || {
                let name = draft.name.text().trim();
                if name.is_empty() {
                    SharedString::from(draft.host.text().trim().to_string())
                } else {
                    SharedString::from(name.to_string())
                }
            },
            |p| SharedString::from(p.display_name()),
        )
    });

    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);
    let connect_sink = Rc::clone(sink);
    let new_sink = Rc::clone(sink);

    let mut target_header = SectionHeader::new(view.msg(RdpKey::DialogSecTarget), ct);
    if is_editing {
        target_header = target_header.trailing_element(
            Button::new("rdp-draft-new", view.msg(RdpKey::DialogBtnNew), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    new_sink(ACTIONS.message(RdpUiMsg::ResetDraft), w, cx);
                }),
        );
    }

    let mut footer_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(ui_rem(8.0));
    if let Some(edit_id) = editing_profile_id {
        let del_sink = Rc::clone(sink);
        footer_row = footer_row.justify_between().child(
            Button::new("rdp-modal-delete", view.msg(CoreKey::CommonDelete), ct)
                .variant(ButtonVariant::DangerOutline)
                .size(ControlSize::Sm)
                .icon(IconName::Trash)
                .motion(motion)
                .on_click(move |w, cx| {
                    del_sink(
                        ACTIONS.message(RdpUiMsg::DeleteProfile(edit_id.clone())),
                        w,
                        cx,
                    );
                }),
        );
    } else {
        footer_row = footer_row.justify_end();
    }
    footer_row = footer_row.child(
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(ui_rem(6.0))
            .child(
                Button::new("rdp-modal-cancel", view.msg(CoreKey::CommonCancel), ct)
                    .variant(ButtonVariant::Ghost)
                    .size(ControlSize::Sm)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        cancel_sink(ACTIONS.message(RdpUiMsg::CloseConnectModal), w, cx);
                    }),
            )
            .child(
                Button::new(
                    "rdp-modal-save",
                    view.msg(if is_editing {
                        RdpKey::DialogBtnUpdate
                    } else {
                        RdpKey::DialogBtnSave
                    }),
                    ct,
                )
                .variant(ButtonVariant::Secondary)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_click(move |w, cx| {
                    save_sink(
                        ACTIONS.message(RdpUiMsg::SaveDraft { connect: false }),
                        w,
                        cx,
                    );
                }),
            )
            .child(
                Button::new("rdp-modal-connect", view.msg(RdpKey::DialogBtnConnect), ct)
                    .variant(ButtonVariant::Primary)
                    .size(ControlSize::Sm)
                    .icon(IconName::Monitor)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        connect_sink(ACTIONS.message(RdpUiMsg::ConnectDraft), w, cx);
                    }),
            ),
    );

    let mut modal = Modal::new("rdp-connect-modal", ct)
        .width(card_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .icon(IconName::Monitor)
        .title(view.msg(if is_editing {
            RdpKey::DialogTitleEdit
        } else {
            RdpKey::DialogTitle
        }));
    if let Some(sub) = editing_subtitle {
        modal = modal.subtitle(sub);
    }
    let mut modal = modal
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(ACTIONS.message(RdpUiMsg::CloseConnectModal), w, cx);
        })
        .footer(footer_row)
        // 1. Target & Credentials
        .child(target_header)
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(ui_rem(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(180.0))
                        .child(render_text_field(
                            view.msg(RdpKey::DialogFieldHost),
                            &draft.host,
                            view.msg(RdpKey::DialogPlaceholderHost),
                            RdpInputFocus::DraftHost,
                            focused_input,
                            draft.validation_error == Some(RdpKey::ErrHostRequired.key())
                                || draft.validation_error == Some(RdpKey::ErrHostInvalid.key()),
                            view,
                            motion,
                            sink,
                        )),
                )
                .child(
                    div()
                        .w(ui_rem(104.0))
                        .flex_shrink_0()
                        .child(render_text_field(
                            view.msg(RdpKey::DialogFieldPort),
                            &draft.port,
                            "3389",
                            RdpInputFocus::DraftPort,
                            focused_input,
                            draft.validation_error == Some(RdpKey::ErrPortInvalid.key()),
                            view,
                            motion,
                            sink,
                        )),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(ui_rem(10.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(180.0))
                        .child(render_text_field(
                            view.msg(RdpKey::DialogFieldUsername),
                            &draft.username,
                            view.msg(RdpKey::DialogPlaceholderUsername),
                            RdpInputFocus::DraftUsername,
                            focused_input,
                            false,
                            view,
                            motion,
                            sink,
                        )),
                )
                .child(
                    div()
                        .w(ui_rem(156.0))
                        .flex_shrink_0()
                        .child(render_text_field(
                            view.msg(RdpKey::DialogFieldDomain),
                            &draft.domain,
                            view.msg(RdpKey::DialogPlaceholderDomain),
                            RdpInputFocus::DraftDomain,
                            focused_input,
                            false,
                            view,
                            motion,
                            sink,
                        )),
                ),
        )
        .child(render_secret_field(
            view.msg(RdpKey::DialogFieldPassword),
            &draft.password,
            draft.password_visible,
            view.msg(RdpKey::DialogPlaceholderPassword),
            RdpInputFocus::DraftPassword,
            focused_input,
            RdpUiMsg::ToggleDraftPasswordVisibility,
            view,
            motion,
            sink,
        ))
        .child(render_text_field(
            view.msg(RdpKey::DialogFieldName),
            &draft.name,
            view.msg(RdpKey::DialogPlaceholderName),
            RdpInputFocus::DraftName,
            focused_input,
            false,
            view,
            motion,
            sink,
        ))
        .child(crate::via_ssh::render_via_ssh_picker(
            draft.via_ssh_host_id.as_deref(),
            view,
            motion,
            sink,
        ))
        // 2. Security & TLS Verification
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecSecurity), ct))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldSecurity),
            sec_seg,
            ct,
        ))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldCertPolicy),
            cert_seg,
            ct,
        ));

    if draft.tls_cert_policy == RdpTlsCertPolicy::AcceptInvalid {
        modal = modal.child(
            Banner::new(
                "rdp-warn-accept-invalid",
                view.msg(RdpKey::DialogWarnAcceptInvalid),
                ct,
            )
            .tone(Tone::Danger)
            .motion(motion),
        );
    }
    if draft.security_protocol == RdpSecurityProtocol::StandardRdp {
        modal = modal.child(
            Banner::new(
                "rdp-warn-standard-rdp",
                view.msg(RdpKey::DialogWarnStandardRdp),
                ct,
            )
            .tone(Tone::Warning)
            .motion(motion),
        );
    }

    // 3. Display & Scaling
    modal = modal
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecDisplay), ct))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldResolution),
            res_seg,
            ct,
        ));

    if matches!(draft.resolution_mode, RdpResolutionMode::Custom { .. }) {
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .gap(ui_rem(10.0))
                .child(div().flex_1().min_w_0().child(render_text_field(
                    view.msg(RdpKey::DialogFieldWidth),
                    &draft.custom_width,
                    "1920",
                    RdpInputFocus::DraftCustomWidth,
                    focused_input,
                    draft.validation_error == Some(RdpKey::ErrDimensionsInvalid.key()),
                    view,
                    motion,
                    sink,
                )))
                .child(div().flex_1().min_w_0().child(render_text_field(
                    view.msg(RdpKey::DialogFieldHeight),
                    &draft.custom_height,
                    "1080",
                    RdpInputFocus::DraftCustomHeight,
                    focused_input,
                    draft.validation_error == Some(RdpKey::ErrDimensionsInvalid.key()),
                    view,
                    motion,
                    sink,
                ))),
        );
    }

    modal = modal
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldMonitorLayout),
            monitor_seg,
            ct,
        ))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(ui_rem(10.0))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_field(
                    view.msg(RdpKey::DialogFieldDpiScale),
                    dpi_seg,
                    ct,
                )))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_field(
                    view.msg(RdpKey::DialogFieldColorDepth),
                    bpp_seg,
                    ct,
                ))),
        )
        // 4. Performance & Experience Flags
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecPerf), ct))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldNetworkPreset),
            preset_seg,
            ct,
        ))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldGraphics),
            gfx_seg,
            ct,
        ))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldCompression),
            comp_seg,
            ct,
        ))
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldTargetFps),
            fps_seg,
            ct,
        ))
        .child(render_experience_checkboxes(draft, view, motion, sink))
        // 5. Input & Redirection
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecInput), ct))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(ui_rem(10.0))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_field(
                    view.msg(RdpKey::DialogFieldClipboard),
                    clip_seg,
                    ct,
                )))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_field(
                    view.msg(RdpKey::DialogFieldAudio),
                    audio_seg,
                    ct,
                ))),
        )
        .child(labeled_field(
            view.msg(RdpKey::DialogFieldKeyboard),
            kb_seg,
            ct,
        ))
        .child(render_checkbox(
            "rdp-draft-view-only",
            draft.view_only,
            view.msg(RdpKey::DialogToggleViewOnly),
            RdpUiMsg::ToggleDraftViewOnly,
            ct,
            motion,
            sink,
        ))
        // 6. Drive Redirection (Sandboxed Local Folder)
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecDrive), ct))
        .child(render_checkbox(
            "rdp-draft-drive-enabled",
            draft.drive_enabled,
            view.msg(RdpKey::DialogToggleDriveEnabled),
            RdpUiMsg::ToggleDraftDriveEnabled,
            ct,
            motion,
            sink,
        ));

    if draft.drive_enabled {
        modal = modal
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(div().flex_1().min_w(ui_rem(240.0)).child(render_dir_field(
                        view.msg(RdpKey::DialogFieldDrivePath),
                        &draft.drive_local_path,
                        view.msg(RdpKey::DialogPlaceholderDrivePath),
                        RdpInputFocus::DraftDrivePath,
                        focused_input,
                        draft.validation_error == Some(RdpKey::ErrDrivePathRequired.key()),
                        view,
                        motion,
                        sink,
                    )))
                    .child(
                        div()
                            .w(ui_rem(132.0))
                            .flex_shrink_0()
                            .child(render_text_field(
                                view.msg(RdpKey::DialogFieldDriveShareName),
                                &draft.drive_share_name,
                                "Pawsh",
                                RdpInputFocus::DraftDriveShareName,
                                focused_input,
                                false,
                                view,
                                motion,
                                sink,
                            )),
                    ),
            )
            .child(render_checkbox(
                "rdp-draft-drive-ro",
                draft.drive_read_only,
                view.msg(RdpKey::DialogToggleDriveReadOnly),
                RdpUiMsg::ToggleDraftDriveReadOnly,
                ct,
                motion,
                sink,
            ))
            .child(
                div()
                    .text_size(ui_rem(11.0))
                    .text_color(ct.text_muted)
                    .child(view.msg(RdpKey::DialogDriveSandboxNote)),
            );
    }

    // 7. RD Gateway (HTTPS MS-TSGU + OS Keychain)
    modal = modal
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecGateway), ct))
        .child(render_checkbox(
            "rdp-draft-gw-enabled",
            draft.gateway_enabled,
            view.msg(RdpKey::DialogToggleGatewayEnabled),
            RdpUiMsg::ToggleDraftGatewayEnabled,
            ct,
            motion,
            sink,
        ));

    if draft.gateway_enabled {
        modal = modal
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(div().flex_1().min_w(ui_rem(200.0)).child(render_text_field(
                        view.msg(RdpKey::DialogFieldGatewayHost),
                        &draft.gateway_host,
                        view.msg(RdpKey::DialogPlaceholderGatewayHost),
                        RdpInputFocus::DraftGatewayHost,
                        focused_input,
                        draft.validation_error == Some(RdpKey::ErrGatewayHostRequired.key()),
                        view,
                        motion,
                        sink,
                    )))
                    .child(
                        div()
                            .w(ui_rem(104.0))
                            .flex_shrink_0()
                            .child(render_text_field(
                                view.msg(RdpKey::DialogFieldGatewayPort),
                                &draft.gateway_port,
                                "443",
                                RdpInputFocus::DraftGatewayPort,
                                focused_input,
                                draft.validation_error == Some(RdpKey::ErrGatewayPortInvalid.key()),
                                view,
                                motion,
                                sink,
                            )),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .gap(ui_rem(10.0))
                    .child(render_checkbox(
                        "rdp-draft-gw-same-creds",
                        draft.gateway_use_same_creds,
                        view.msg(RdpKey::DialogToggleGatewaySameCreds),
                        RdpUiMsg::ToggleDraftGatewaySameCreds,
                        ct,
                        motion,
                        sink,
                    ))
                    .child(render_checkbox(
                        "rdp-draft-gw-bypass-local",
                        draft.gateway_bypass_local,
                        view.msg(RdpKey::DialogToggleGatewayBypassLocal),
                        RdpUiMsg::ToggleDraftGatewayBypassLocal,
                        ct,
                        motion,
                        sink,
                    )),
            );

        if !draft.gateway_use_same_creds {
            modal =
                modal
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .gap(ui_rem(10.0))
                            .child(div().flex_1().min_w(ui_rem(180.0)).child(render_text_field(
                                view.msg(RdpKey::DialogFieldGatewayUsername),
                                &draft.gateway_username,
                                view.msg(RdpKey::DialogPlaceholderUsername),
                                RdpInputFocus::DraftGatewayUsername,
                                focused_input,
                                false,
                                view,
                                motion,
                                sink,
                            )))
                            .child(div().w(ui_rem(156.0)).flex_shrink_0().child(
                                render_text_field(
                                    view.msg(RdpKey::DialogFieldGatewayDomain),
                                    &draft.gateway_domain,
                                    view.msg(RdpKey::DialogPlaceholderDomain),
                                    RdpInputFocus::DraftGatewayDomain,
                                    focused_input,
                                    false,
                                    view,
                                    motion,
                                    sink,
                                ),
                            )),
                    )
                    .child(render_secret_field(
                        view.msg(RdpKey::DialogFieldGatewayPassword),
                        &draft.gateway_password,
                        draft.gateway_password_visible,
                        view.msg(RdpKey::DialogPlaceholderGatewayPassword),
                        RdpInputFocus::DraftGatewayPassword,
                        focused_input,
                        RdpUiMsg::ToggleDraftGatewayPasswordVisibility,
                        view,
                        motion,
                        sink,
                    ));
        }

        modal = modal.child(
            div()
                .text_size(ui_rem(11.0))
                .text_color(ct.text_muted)
                .child(view.msg(RdpKey::DialogGatewayKeychainHint)),
        );
    }

    if let Some(err_detail) = gateway_keychain_error {
        let notice = RdpKey::notice_gateway_keychain_save_failed(err_detail)
            .format_static(view.i18n.locale());
        modal = modal.child(
            Banner::new("rdp-gw-keychain-err", notice, ct)
                .tone(Tone::Warning)
                .motion(motion),
        );
    }

    if let Some(err_key) = draft.validation_error {
        modal = modal.child(
            Banner::new("rdp-draft-err", view.tr(err_key), ct)
                .tone(Tone::Danger)
                .motion(motion),
        );
    }

    modal
        .child(Divider::horizontal(ct))
        .child(
            SectionHeader::new(view.msg(RdpKey::DialogSecSaved), ct)
                .trailing(config.profiles.len().to_string()),
        )
        .child(saved_col)
        .into_any_element()
}

fn render_experience_checkboxes(
    draft: &RdpProfileDraft,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap(ui_rem(10.0))
        .child(render_checkbox(
            "rdp-draft-bitmap-cache",
            draft.bitmap_caching,
            view.msg(RdpKey::DialogToggleBitmapCache),
            RdpUiMsg::ToggleDraftBitmapCaching,
            ct,
            motion,
            sink,
        ))
        .child(render_checkbox(
            "rdp-draft-exp-font",
            draft.experience.font_smoothing,
            view.msg(RdpKey::DialogToggleFontSmoothing),
            RdpUiMsg::ToggleDraftExpFontSmoothing,
            ct,
            motion,
            sink,
        ))
        .child(render_checkbox(
            "rdp-draft-exp-wallpaper",
            draft.experience.show_wallpaper,
            view.msg(RdpKey::DialogToggleWallpaper),
            RdpUiMsg::ToggleDraftExpWallpaper,
            ct,
            motion,
            sink,
        ))
        .child(render_checkbox(
            "rdp-draft-exp-drag",
            draft.experience.full_window_drag,
            view.msg(RdpKey::DialogToggleFullWindowDrag),
            RdpUiMsg::ToggleDraftExpFullWindowDrag,
            ct,
            motion,
            sink,
        ))
        .child(render_checkbox(
            "rdp-draft-exp-menu",
            draft.experience.menu_animations,
            view.msg(RdpKey::DialogToggleMenuAnim),
            RdpUiMsg::ToggleDraftExpMenuAnimations,
            ct,
            motion,
            sink,
        ))
        .child(render_checkbox(
            "rdp-draft-exp-themes",
            draft.experience.visual_themes,
            view.msg(RdpKey::DialogToggleThemes),
            RdpUiMsg::ToggleDraftExpVisualThemes,
            ct,
            motion,
            sink,
        ))
        .child(render_checkbox(
            "rdp-draft-exp-comp",
            draft.experience.desktop_composition,
            view.msg(RdpKey::DialogToggleComposition),
            RdpUiMsg::ToggleDraftExpComposition,
            ct,
            motion,
            sink,
        ))
        .into_any_element()
}

fn render_checkbox(
    id: &'static str,
    checked: bool,
    label: SharedString,
    msg: RdpUiMsg,
    ct: &pawsh_ui::components::ComponentTheme,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let cb_sink = Rc::clone(sink);
    Checkbox::new(id, checked, IconName::Check, ct)
        .label(label)
        .motion(motion)
        .on_toggle(move |w, cx| {
            cb_sink(ACTIONS.message(msg.clone()), w, cx);
        })
        .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "directory field builder takes label, edit state, placeholder, focus IDs, validation flag, view, motion, and sink"
)]
fn render_dir_field(
    label: impl Into<SharedString>,
    state: &TextEditState,
    placeholder: impl Into<SharedString>,
    focus: RdpInputFocus,
    active_focus: Option<RdpInputFocus>,
    invalid: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let browse_sink = Rc::clone(sink);

    let input = TextInput::from_state(focus.element_id(), state, ct)
        .placeholder(placeholder)
        .focused(active_focus == Some(focus))
        .invalid(invalid)
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(move |w, cx| {
            focus_sink(ACTIONS.message(RdpUiMsg::FocusInput(Some(focus))), w, cx);
        })
        .on_selection_change(move |anchor, cursor, w, cx| {
            sel_sink(
                ACTIONS.message(RdpUiMsg::SetSelection {
                    focus,
                    anchor,
                    cursor,
                }),
                w,
                cx,
            );
        });

    let input_row = pawsh_ui::browse_dir_input_row(
        focus.element_id(),
        input,
        None,
        view.i18n.as_ref(),
        ct,
        move |chosen, w, cx| {
            browse_sink(
                ACTIONS.message(RdpUiMsg::SetFieldText {
                    focus,
                    text: chosen,
                }),
                w,
                cx,
            );
        },
    )
    .size(ControlSize::Sm)
    .motion(motion);

    labeled_field(label, input_row, ct).into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "text field builder takes label, edit state, placeholder, focus IDs, validation flag, view, motion, and sink"
)]
pub fn render_text_field(
    label: impl Into<SharedString>,
    state: &TextEditState,
    placeholder: impl Into<SharedString>,
    focus: RdpInputFocus,
    active_focus: Option<RdpInputFocus>,
    invalid: bool,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

    labeled_input(
        label,
        TextInput::from_state(focus.element_id(), state, ct)
            .placeholder(placeholder)
            .focused(active_focus == Some(focus))
            .invalid(invalid)
            .size(ControlSize::Sm)
            .motion(motion)
            .on_focus(move |w, cx| {
                focus_sink(ACTIONS.message(RdpUiMsg::FocusInput(Some(focus))), w, cx);
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                sel_sink(
                    ACTIONS.message(RdpUiMsg::SetSelection {
                        focus,
                        anchor,
                        cursor,
                    }),
                    w,
                    cx,
                );
            }),
        ct,
    )
    .into_any_element()
}

#[allow(
    clippy::too_many_arguments,
    reason = "secret field builder takes label, edit state, reveal state, placeholder, focus IDs, toggle msg, view, motion, and sink"
)]
pub fn render_secret_field(
    label: impl Into<SharedString>,
    state: &TextEditState,
    revealed: bool,
    placeholder: impl Into<SharedString>,
    focus: RdpInputFocus,
    active_focus: Option<RdpInputFocus>,
    toggle_msg: RdpUiMsg,
    view: &WorkspaceRenderView<'_>,
    motion: MotionPolicy,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let toggle_sink = Rc::clone(sink);

    labeled_field(
        label,
        SecretInput::new(
            focus.element_id(),
            state.text().to_string(),
            revealed,
            IconName::Eye,
            IconName::EyeOff,
            ct,
        )
        .selection(state.selection_anchor(), state.cursor())
        .placeholder(placeholder)
        .focused(active_focus == Some(focus))
        .size(ControlSize::Sm)
        .motion(motion)
        .on_focus(move |w, cx| {
            focus_sink(ACTIONS.message(RdpUiMsg::FocusInput(Some(focus))), w, cx);
        })
        .on_selection_change(move |anchor, cursor, w, cx| {
            sel_sink(
                ACTIONS.message(RdpUiMsg::SetSelection {
                    focus,
                    anchor,
                    cursor,
                }),
                w,
                cx,
            );
        })
        .on_toggle_reveal(move |w, cx| {
            toggle_sink(ACTIONS.message(toggle_msg.clone()), w, cx);
        }),
        ct,
    )
    .into_any_element()
}
