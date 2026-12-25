//! Bilingual Z5 RDP Connect & Saved Profiles Editor modal (`OVERLAY_RDP_CONNECT`).

use crate::PLUGIN_ID;
use crate::config::{
    DPI_SCALE_PRESETS, FPS_PRESETS, RdpAudioMode, RdpBulkCompression, RdpColorDepth,
    RdpGraphicsPipeline, RdpKeyboardMode, RdpNetworkPreset, RdpPluginConfig, RdpResolutionMode,
    RdpResolutionPreset, RdpSecurityProtocol, RdpTlsCertPolicy,
};
use crate::i18n::RdpKey;
use crate::ui_plugin::{RdpInputFocus, RdpProfileDraft, RdpUiMsg};
use gpui_kit::{AnyElement, FontWeight, IntoElement, ParentElement, SharedString, Styled, div, px};
use pawsh_core::{CoreKey, DesktopClipboardMode};
use pawsh_plugin_api::HostAction;
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Checkbox, Chip, ControlSize, Divider, IconButton,
    ListRow, Modal, SecretInput, SectionHeader, SegmentedControl, SegmentedItem, TextEditState,
    TextInput, Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, MotionPolicy, WorkspaceRenderView};
use std::rc::Rc;

/// Renders the centered Z5 RDP Connection & Profile Manager modal.
pub fn render_rdp_connect_modal(
    config: &RdpPluginConfig,
    draft: &RdpProfileDraft,
    focused_input: Option<RdpInputFocus>,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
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
                    sec_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDraftSecurity(proto)),
                        w,
                        cx,
                    );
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
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDraftCertPolicy(RdpTlsCertPolicy::from_index(idx)),
            ),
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
                    res_sink(HostAction::plugin_message(PLUGIN_ID, msg.clone()), w, cx);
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
            dpi_sink(
                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDraftDpiScale(dpi)),
                w,
                cx,
            );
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
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDraftColorDepth(RdpColorDepth::from_index(idx)),
            ),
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
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::SetDraftNetworkPreset(preset),
                        ),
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
                    gfx_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDraftGraphics(gfx)),
                        w,
                        cx,
                    );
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
                    comp_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDraftCompression(comp)),
                        w,
                        cx,
                    );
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
            fps_sink(
                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDraftTargetFps(fps)),
                w,
                cx,
            );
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
        clip_sink(
            HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDraftClipboard(mode)),
            w,
            cx,
        );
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
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDraftAudio(RdpAudioMode::from_index(idx)),
            ),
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
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDraftKeyboard(RdpKeyboardMode::from_index(idx)),
            ),
            w,
            cx,
        );
    });

    // --- Saved profiles list ---
    let mut saved_col = div().w_full().flex().flex_col().gap(px(4.0));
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

            saved_col = saved_col.child(
                ListRow::new(("rdp-saved-row", idx), profile.display_name(), ct)
                    .subtitle(profile.display_subtitle())
                    .icon(IconName::Monitor.asset_path())
                    .motion(motion)
                    .on_click(move |w, cx| {
                        c_sink(
                            HostAction::plugin_message(
                                PLUGIN_ID,
                                RdpUiMsg::ConnectProfile(p_conn.clone()),
                            ),
                            w,
                            cx,
                        );
                    })
                    .trailing(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                Badge::new(view.msg(profile.security_protocol.message_key()), ct)
                                    .tone(Tone::Neutral),
                            )
                            .child(
                                IconButton::new(("rdp-edit-btn", idx), IconName::Edit, ct)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(13.0)
                                    .tooltip(view.msg(CoreKey::CommonEdit))
                                    .motion(motion)
                                    .on_click(move |w, cx| {
                                        e_sink(
                                            HostAction::plugin_message(
                                                PLUGIN_ID,
                                                RdpUiMsg::EditProfile(p_edit.clone()),
                                            ),
                                            w,
                                            cx,
                                        );
                                    }),
                            )
                            .child(
                                IconButton::new(("rdp-del-btn", idx), IconName::Trash, ct)
                                    .variant(ButtonVariant::Ghost)
                                    .box_size(22.0)
                                    .icon_size(13.0)
                                    .tooltip(view.msg(CoreKey::CommonDelete))
                                    .motion(motion)
                                    .on_click(move |w, cx| {
                                        d_sink(
                                            HostAction::plugin_message(
                                                PLUGIN_ID,
                                                RdpUiMsg::DeleteProfile(p_del.clone()),
                                            ),
                                            w,
                                            cx,
                                        );
                                    }),
                            ),
                    ),
            );
        }
    }

    // --- Modal assembly ---
    let dismiss_sink = Rc::clone(sink);
    let cancel_sink = Rc::clone(sink);
    let save_sink = Rc::clone(sink);
    let connect_sink = Rc::clone(sink);

    let mut modal = Modal::new("rdp-connect-modal", ct)
        .width(card_w)
        .max_height(modal_max_h)
        .scrollable(true)
        .icon(IconName::Monitor)
        .title(view.msg(RdpKey::DialogTitle))
        .close_icon(IconName::Close)
        .close_tooltip(view.msg(CoreKey::CommonClose))
        .motion(motion)
        .on_dismiss(move |w, cx| {
            dismiss_sink(
                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::CloseConnectModal),
                w,
                cx,
            );
        })
        .footer(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(ui_rem(6.0))
                        .child(
                            Button::new(
                                "rdp-modal-cancel",
                                view.msg(CoreKey::CommonCancel),
                                ct,
                            )
                            .variant(ButtonVariant::Ghost)
                            .size(ControlSize::Sm)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                cancel_sink(
                                    HostAction::plugin_message(
                                        PLUGIN_ID,
                                        RdpUiMsg::CloseConnectModal,
                                    ),
                                    w,
                                    cx,
                                );
                            }),
                        )
                        .child(
                            Button::new("rdp-modal-save", view.msg(RdpKey::DialogBtnSave), ct)
                                .variant(ButtonVariant::Secondary)
                                .size(ControlSize::Sm)
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    save_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            RdpUiMsg::SaveDraft { connect: false },
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            Button::new(
                                "rdp-modal-connect",
                                view.msg(RdpKey::DialogBtnConnect),
                                ct,
                            )
                            .variant(ButtonVariant::Primary)
                            .size(ControlSize::Sm)
                            .icon(IconName::Monitor)
                            .motion(motion)
                            .on_click(move |w, cx| {
                                connect_sink(
                                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ConnectDraft),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                ),
        )
        // 1. Target & Credentials
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecTarget), ct))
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
        // 2. Security & TLS Verification
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecSecurity), ct))
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldSecurity),
            sec_seg.into_any_element(),
            theme.text,
        ))
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldCertPolicy),
            cert_seg.into_any_element(),
            theme.text,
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
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldResolution),
            res_seg.into_any_element(),
            theme.text,
        ));

    if matches!(draft.resolution_mode, RdpResolutionMode::Custom { .. }) {
        modal = modal.child(
            div()
                .w_full()
                .flex()
                .gap(px(10.0))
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
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .gap(ui_rem(10.0))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_block(
                    view.msg(RdpKey::DialogFieldDpiScale),
                    dpi_seg.into_any_element(),
                    theme.text,
                )))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_block(
                    view.msg(RdpKey::DialogFieldColorDepth),
                    bpp_seg.into_any_element(),
                    theme.text,
                ))),
        )
        // 4. Performance & Experience Flags
        .child(Divider::horizontal(ct))
        .child(SectionHeader::new(view.msg(RdpKey::DialogSecPerf), ct))
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldNetworkPreset),
            preset_seg.into_any_element(),
            theme.text,
        ))
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldGraphics),
            gfx_seg.into_any_element(),
            theme.text,
        ))
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldCompression),
            comp_seg.into_any_element(),
            theme.text,
        ))
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldTargetFps),
            fps_seg.into_any_element(),
            theme.text,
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
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_block(
                    view.msg(RdpKey::DialogFieldClipboard),
                    clip_seg.into_any_element(),
                    theme.text,
                )))
                .child(div().flex_1().min_w(ui_rem(240.0)).child(labeled_block(
                    view.msg(RdpKey::DialogFieldAudio),
                    audio_seg.into_any_element(),
                    theme.text,
                ))),
        )
        .child(labeled_block(
            view.msg(RdpKey::DialogFieldKeyboard),
            kb_seg.into_any_element(),
            theme.text,
        ))
        .child(render_checkbox(
            "rdp-draft-view-only",
            draft.view_only,
            view.msg(RdpKey::DialogToggleViewOnly),
            RdpUiMsg::ToggleDraftViewOnly,
            ct,
            motion,
            sink,
        ));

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
        .gap(px(10.0))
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
            cb_sink(HostAction::plugin_message(PLUGIN_ID, msg.clone()), w, cx);
        })
        .into_any_element()
}

fn labeled_block(
    label: SharedString,
    control: AnyElement,
    text_color: gpui_kit::Hsla,
) -> AnyElement {
    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(4.0))
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(text_color)
                .child(label),
        )
        .child(control)
        .into_any_element()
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
    let theme = view.theme;
    let ct = &theme.components;
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(label.into()),
        )
        .child(
            TextInput::new(focus.element_id(), state.text().to_string(), ct)
                .selection(state.selection_anchor(), state.cursor())
                .placeholder(placeholder)
                .focused(active_focus == Some(focus))
                .invalid(invalid)
                .size(ControlSize::Sm)
                .motion(motion)
                .on_focus(move |w, cx| {
                    focus_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::FocusInput(Some(focus))),
                        w,
                        cx,
                    );
                })
                .on_selection_change(move |anchor, cursor, w, cx| {
                    sel_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::SetSelection {
                                focus,
                                anchor,
                                cursor,
                            },
                        ),
                        w,
                        cx,
                    );
                }),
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
    let theme = view.theme;
    let ct = &theme.components;
    let focus_sink = Rc::clone(sink);
    let sel_sink = Rc::clone(sink);
    let toggle_sink = Rc::clone(sink);

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(ui_rem(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .child(label.into()),
        )
        .child(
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
                focus_sink(
                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::FocusInput(Some(focus))),
                    w,
                    cx,
                );
            })
            .on_selection_change(move |anchor, cursor, w, cx| {
                sel_sink(
                    HostAction::plugin_message(
                        PLUGIN_ID,
                        RdpUiMsg::SetSelection {
                            focus,
                            anchor,
                            cursor,
                        },
                    ),
                    w,
                    cx,
                );
            })
            .on_toggle_reveal(move |w, cx| {
                toggle_sink(
                    HostAction::plugin_message(PLUGIN_ID, toggle_msg.clone()),
                    w,
                    cx,
                );
            }),
        )
        .into_any_element()
}
