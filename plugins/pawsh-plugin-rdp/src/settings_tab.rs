//! Bilingual global `Preferences -> RDP` settings tab (`TAB_RDP`).

use crate::PLUGIN_ID;
use crate::config::{
    DPI_SCALE_PRESETS, FPS_PRESETS, RdpAudioMode, RdpBulkCompression, RdpColorDepth,
    RdpGraphicsPipeline, RdpKeyboardMode, RdpNetworkPreset, RdpPluginConfig, RdpSecurityProtocol,
    RdpTlsCertPolicy,
};
use crate::i18n::RdpKey;
use crate::rdp::tls::format_fingerprint_display;
use crate::ui_plugin::RdpUiMsg;
use gpui_kit::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement, Styled,
    div,
};
use pawsh_core::CoreKey;
use pawsh_plugin_api::{HostAction, SettingsBadgeTone, SettingsSubSectionDescriptor};
use pawsh_ui::components::{
    Badge, Banner, Button, ButtonVariant, Card, Chip, ControlSize, GroupRowPosition, IconButton,
    ListRow, SectionHeader, SegmentedControl, SegmentedItem, SettingRow, SettingsGroup, ToggleRow,
    Tone,
};
use pawsh_ui::ui_rem;
use pawsh_ui::{HostActionSink, IconName, WorkspaceRenderView};
use std::rc::Rc;

/// Sub-section slug for Saved RDP Profiles.
pub const SUB_RDP_PROFILES: &str = "profiles";
/// Sub-section slug for RDP Security & Certificates.
pub const SUB_RDP_SECURITY: &str = "security";
/// Sub-section slug for RDP Display, Performance & Experience.
pub const SUB_RDP_DISPLAY: &str = "display";

/// Builds the macOS-style secondary sub-menu descriptors for `Preferences -> RDP`.
pub fn build_rdp_sub_sections(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
) -> Vec<SettingsSubSectionDescriptor> {
    let sec_badge = format!(
        "{} · {}",
        view.msg(config.default_security_protocol.message_key()),
        view.msg(config.default_tls_cert_policy.message_key()),
    );
    let sec_tone = match config.default_tls_cert_policy {
        RdpTlsCertPolicy::AcceptInvalid => SettingsBadgeTone::Warning,
        RdpTlsCertPolicy::Strict => SettingsBadgeTone::Success,
        RdpTlsCertPolicy::Tofu => SettingsBadgeTone::Neutral,
    };
    let display_badge = format!(
        "{} · {} FPS",
        view.msg(config.default_graphics_pipeline.message_key()),
        config.default_target_fps,
    );

    vec![
        SettingsSubSectionDescriptor::new(
            SUB_RDP_PROFILES,
            RdpKey::DialogSecSaved.key(),
            RdpKey::SubProfilesDesc.key(),
        )
        .with_icon_path(IconName::Monitor.asset_path())
        .with_badge(
            view.fmt(RdpKey::settings_saved_count(config.profiles.len()))
                .to_string(),
            if config.profiles.is_empty() {
                SettingsBadgeTone::Neutral
            } else {
                SettingsBadgeTone::Accent
            },
        )
        .with_keywords([
            RdpKey::SettingsOpenConnect.key(),
            "profiles",
            "saved",
            "rdp",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_RDP_SECURITY,
            RdpKey::SubSecurityTitle.key(),
            RdpKey::SubSecurityDesc.key(),
        )
        .with_icon_path(IconName::ShieldCheck.asset_path())
        .with_badge(sec_badge, sec_tone)
        .with_keywords([
            RdpKey::DialogFieldSecurity.key(),
            RdpKey::DialogFieldCertPolicy.key(),
            RdpKey::SettingsSecTrustedCerts.key(),
            RdpKey::SettingsClearCerts.key(),
            "nla",
            "tls",
            "tofu",
            "certificate",
        ]),
        SettingsSubSectionDescriptor::new(
            SUB_RDP_DISPLAY,
            RdpKey::SubDisplayTitle.key(),
            RdpKey::SubDisplayDesc.key(),
        )
        .with_icon_path(IconName::Sliders.asset_path())
        .with_badge(display_badge, SettingsBadgeTone::Neutral)
        .with_keywords([
            RdpKey::SettingsSecDefaults.key(),
            RdpKey::SettingsSecExperience.key(),
            RdpKey::DialogFieldNetworkPreset.key(),
            RdpKey::DialogFieldGraphics.key(),
            RdpKey::DialogFieldCompression.key(),
            RdpKey::DialogFieldColorDepth.key(),
            RdpKey::DialogFieldTargetFps.key(),
            RdpKey::DialogFieldDpiScale.key(),
            RdpKey::DialogFieldAudio.key(),
            RdpKey::DialogFieldKeyboard.key(),
            "egfx",
            "bitmap cache",
            "dpi",
            "audio",
        ]),
    ]
}

/// Renders the compact Level-1 overview summary card shown above RDP sub-menu rows.
pub fn render_rdp_overview_header(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();
    let open_sink = Rc::clone(sink);

    let sec_tone = match config.default_tls_cert_policy {
        RdpTlsCertPolicy::AcceptInvalid => Tone::Warning,
        RdpTlsCertPolicy::Strict => Tone::Success,
        RdpTlsCertPolicy::Tofu => Tone::Neutral,
    };

    let mut body = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(ui_rem(8.0))
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(ui_rem(8.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(ui_rem(160.0))
                        .flex()
                        .flex_col()
                        .gap(ui_rem(2.0))
                        .child(
                            div()
                                .text_size(ui_rem(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text)
                                .child(view.msg(RdpKey::SidebarSectionTitle)),
                        )
                        .child(
                            div()
                                .text_size(ui_rem(11.5))
                                .text_color(theme.text_muted)
                                .child(
                                    view.fmt(RdpKey::settings_saved_count(config.profiles.len())),
                                ),
                        ),
                )
                .child(
                    Button::new(
                        "rdp-overview-open",
                        view.msg(RdpKey::SettingsOpenConnect),
                        ct,
                    )
                    .variant(ButtonVariant::Subtle)
                    .size(ControlSize::Sm)
                    .icon(IconName::Monitor)
                    .motion(motion)
                    .on_click(move |w, cx| {
                        open_sink(
                            HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::OpenConnectModal),
                            w,
                            cx,
                        );
                    }),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(ui_rem(6.0))
                .child(
                    Badge::new(
                        format!(
                            "{} · {}",
                            view.msg(config.default_security_protocol.message_key()),
                            view.msg(config.default_tls_cert_policy.message_key()),
                        ),
                        ct,
                    )
                    .tone(sec_tone)
                    .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        format!(
                            "{} · {} FPS",
                            view.msg(config.default_graphics_pipeline.message_key()),
                            config.default_target_fps,
                        ),
                        ct,
                    )
                    .tone(Tone::Accent)
                    .size(ControlSize::Xs),
                )
                .child(
                    Badge::new(
                        view.fmt(RdpKey::settings_certs_count(config.known_hosts.len())),
                        ct,
                    )
                    .tone(Tone::Neutral)
                    .size(ControlSize::Xs),
                ),
        );

    if config.default_tls_cert_policy == RdpTlsCertPolicy::AcceptInvalid {
        body = body.child(
            Banner::new(
                "rdp-overview-warn-invalid-cert",
                view.msg(RdpKey::DialogWarnAcceptInvalid),
                ct,
            )
            .tone(Tone::Warning)
            .motion(motion),
        );
    }

    Card::new(ct)
        .padding(12.0)
        .motion(motion)
        .child(body)
        .into_any_element()
}

/// Renders a drilled-in sub-section for `Preferences -> RDP` in Sub-Menu mode.
pub fn render_rdp_settings_sub_section(
    config: &RdpPluginConfig,
    sub_section_id: &str,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(header)
            .child(body)
    };

    match sub_section_id {
        SUB_RDP_PROFILES => {
            let open_sink = Rc::clone(sink);
            let header = SectionHeader::new(view.msg(RdpKey::DialogSecSaved), ct).trailing_element(
                Button::new(
                    "rdp-sub-profiles-open",
                    view.msg(RdpKey::SettingsOpenConnect),
                    ct,
                )
                .variant(ButtonVariant::Subtle)
                .size(ControlSize::Xs)
                .icon(IconName::Monitor)
                .motion(motion)
                .on_click(move |w, cx| {
                    open_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::OpenConnectModal),
                        w,
                        cx,
                    );
                }),
            );
            section(header, render_rdp_profiles_list(config, view, sink)).into_any_element()
        }
        SUB_RDP_SECURITY => {
            let (certs_header, certs_col) = render_rdp_certs_section(config, view, sink);
            let mut page = div()
                .w_full()
                .min_w(ui_rem(0.0))
                .flex()
                .flex_col()
                .gap(ui_rem(14.0))
                .child(section(
                    SectionHeader::new(view.msg(RdpKey::DialogSecSecurity), ct),
                    render_rdp_security_group(config, view, sink).into_any_element(),
                ));
            if config.default_tls_cert_policy == RdpTlsCertPolicy::AcceptInvalid {
                page = page.child(
                    Banner::new(
                        "rdp-sub-warn-invalid-cert",
                        view.msg(RdpKey::DialogWarnAcceptInvalid),
                        ct,
                    )
                    .tone(Tone::Warning)
                    .motion(motion),
                );
            }
            page.child(section(certs_header, certs_col))
                .into_any_element()
        }
        SUB_RDP_DISPLAY => div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(14.0))
            .child(section(
                SectionHeader::new(view.msg(RdpKey::SettingsSecDefaults), ct),
                render_rdp_display_defaults_group(config, view, sink).into_any_element(),
            ))
            .child(section(
                SectionHeader::new(view.msg(RdpKey::SettingsSecExperience), ct),
                render_rdp_experience_group(config, view, sink).into_any_element(),
            ))
            .into_any_element(),
        _ => render_rdp_settings_tab(config, view, sink),
    }
}

/// Renders the `RDP` Preferences tab (Flat mode).
pub fn render_rdp_settings_tab(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let (certs_header, certs_col) = render_rdp_certs_section(config, view, sink);

    let (sec_row, cert_row) = build_rdp_security_rows(config, view, sink);
    let mut defaults_group = SettingsGroup::new(ct)
        .motion(motion)
        .child(sec_row)
        .child(cert_row);
    for row in build_rdp_display_rows(config, view, sink) {
        defaults_group = defaults_group.child(row);
    }

    let section = |header: SectionHeader, body: AnyElement| {
        div()
            .w_full()
            .min_w(ui_rem(0.0))
            .flex()
            .flex_col()
            .gap(ui_rem(6.0))
            .child(header)
            .child(body)
    };

    div()
        .w_full()
        .min_w(ui_rem(0.0))
        .flex()
        .flex_col()
        .gap(ui_rem(14.0))
        .child(render_rdp_overview_header(config, view, sink))
        .child(section(
            SectionHeader::new(view.msg(RdpKey::DialogSecSaved), ct)
                .trailing(config.profiles.len().to_string()),
            render_rdp_profiles_list(config, view, sink),
        ))
        .child(section(
            SectionHeader::new(view.msg(RdpKey::SettingsSecDefaults), ct),
            defaults_group.into_any_element(),
        ))
        .child(section(
            SectionHeader::new(view.msg(RdpKey::SettingsSecExperience), ct),
            render_rdp_experience_group(config, view, sink).into_any_element(),
        ))
        .child(section(certs_header, certs_col))
        .into_any_element()
}

fn build_rdp_security_rows(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> (SettingRow, SettingRow) {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let mut sec_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, s) in RdpSecurityProtocol::ALL.iter().enumerate() {
        let sec_sink = Rc::clone(sink);
        let proto = *s;
        sec_seg = sec_seg.child(
            Chip::new(("rdp-set-sec", idx), view.msg(s.message_key()), ct)
                .active(config.default_security_protocol == proto)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    sec_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDefaultSecurity(proto)),
                        w,
                        cx,
                    );
                }),
        );
    }

    let cert_sink = Rc::clone(sink);
    let cert_seg = SegmentedControl::new(
        "rdp-set-cert",
        RdpTlsCertPolicy::ALL
            .iter()
            .map(|p| SegmentedItem::new(view.msg(p.message_key())))
            .collect(),
        config.default_tls_cert_policy.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        cert_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDefaultCertPolicy(RdpTlsCertPolicy::from_index(idx)),
            ),
            w,
            cx,
        );
    });

    (
        SettingRow::new("rdp-set-sec-row", view.msg(RdpKey::DialogFieldSecurity), ct)
            .stacked(true)
            .control(sec_seg)
            .motion(motion),
        SettingRow::new(
            "rdp-set-cert-row",
            view.msg(RdpKey::DialogFieldCertPolicy),
            ct,
        )
        .stacked(true)
        .control(cert_seg)
        .motion(motion),
    )
}

fn render_rdp_security_group(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let (sec_row, cert_row) = build_rdp_security_rows(config, view, sink);
    SettingsGroup::new(ct)
        .motion(motion)
        .child(sec_row)
        .child(cert_row)
}

fn build_rdp_display_rows(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> Vec<SettingRow> {
    let ct = &view.theme.components;
    let motion = view.effective_motion();

    let mut preset_seg = div().w_full().flex().flex_wrap().gap(ui_rem(5.0));
    for (idx, p) in RdpNetworkPreset::ALL.iter().enumerate() {
        let preset_sink = Rc::clone(sink);
        let preset = *p;
        preset_seg = preset_seg.child(
            Chip::new(("rdp-set-preset", idx), view.msg(p.message_key()), ct)
                .active(config.default_network_preset == preset)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    preset_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::SetDefaultNetworkPreset(preset),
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
            Chip::new(("rdp-set-gfx", idx), view.msg(g.message_key()), ct)
                .active(config.default_graphics_pipeline == gfx)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    gfx_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDefaultGraphics(gfx)),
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
            Chip::new(("rdp-set-comp", idx), c.label(), ct)
                .active(config.default_bulk_compression == comp)
                .bordered(true)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    comp_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::SetDefaultCompression(comp),
                        ),
                        w,
                        cx,
                    );
                }),
        );
    }

    let bpp_sink = Rc::clone(sink);
    let bpp_seg = SegmentedControl::new(
        "rdp-set-bpp",
        RdpColorDepth::ALL
            .iter()
            .map(|d| SegmentedItem::new(d.label()))
            .collect(),
        config.default_color_depth.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        bpp_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDefaultColorDepth(RdpColorDepth::from_index(idx)),
            ),
            w,
            cx,
        );
    });

    let fps_idx = FPS_PRESETS
        .iter()
        .position(|&f| f == config.default_target_fps)
        .unwrap_or(2);
    let fps_sink = Rc::clone(sink);
    let fps_seg = SegmentedControl::new(
        "rdp-set-fps",
        FPS_PRESETS
            .iter()
            .map(|&f| SegmentedItem::new(format!("{f} FPS")))
            .collect(),
        fps_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        if let Some(&fps) = FPS_PRESETS.get(idx) {
            fps_sink(
                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDefaultTargetFps(fps)),
                w,
                cx,
            );
        }
    });

    let dpi_idx = DPI_SCALE_PRESETS
        .iter()
        .position(|&d| d == config.default_dpi_scale_percent)
        .unwrap_or(0);
    let dpi_sink = Rc::clone(sink);
    let dpi_seg = SegmentedControl::new(
        "rdp-set-dpi",
        DPI_SCALE_PRESETS
            .iter()
            .map(|&d| SegmentedItem::new(format!("{d}%")))
            .collect(),
        dpi_idx,
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        if let Some(&dpi) = DPI_SCALE_PRESETS.get(idx) {
            dpi_sink(
                HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::SetDefaultDpiScale(dpi)),
                w,
                cx,
            );
        }
    });

    let audio_sink = Rc::clone(sink);
    let audio_seg = SegmentedControl::new(
        "rdp-set-audio",
        RdpAudioMode::ALL
            .iter()
            .map(|a| SegmentedItem::new(view.msg(a.message_key())))
            .collect(),
        config.default_audio_mode.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        audio_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDefaultAudio(RdpAudioMode::from_index(idx)),
            ),
            w,
            cx,
        );
    });

    let kb_sink = Rc::clone(sink);
    let kb_seg = SegmentedControl::new(
        "rdp-set-kb",
        RdpKeyboardMode::ALL
            .iter()
            .map(|k| SegmentedItem::new(view.msg(k.message_key())))
            .collect(),
        config.default_keyboard_mode.index(),
        ct,
    )
    .size(ControlSize::Sm)
    .motion(motion)
    .on_change(move |idx, w, cx| {
        kb_sink(
            HostAction::plugin_message(
                PLUGIN_ID,
                RdpUiMsg::SetDefaultKeyboard(RdpKeyboardMode::from_index(idx)),
            ),
            w,
            cx,
        );
    });

    vec![
        SettingRow::new(
            "rdp-set-preset-row",
            view.msg(RdpKey::DialogFieldNetworkPreset),
            ct,
        )
        .stacked(true)
        .control(preset_seg)
        .motion(motion),
        SettingRow::new("rdp-set-gfx-row", view.msg(RdpKey::DialogFieldGraphics), ct)
            .stacked(true)
            .control(gfx_seg)
            .motion(motion),
        SettingRow::new(
            "rdp-set-comp-row",
            view.msg(RdpKey::DialogFieldCompression),
            ct,
        )
        .stacked(true)
        .control(comp_seg)
        .motion(motion),
        SettingRow::new(
            "rdp-set-bpp-row",
            view.msg(RdpKey::DialogFieldColorDepth),
            ct,
        )
        .stacked(true)
        .control(bpp_seg)
        .motion(motion),
        SettingRow::new(
            "rdp-set-fps-row",
            view.msg(RdpKey::DialogFieldTargetFps),
            ct,
        )
        .stacked(true)
        .control(fps_seg)
        .motion(motion),
        SettingRow::new("rdp-set-dpi-row", view.msg(RdpKey::DialogFieldDpiScale), ct)
            .stacked(true)
            .control(dpi_seg)
            .motion(motion),
        SettingRow::new("rdp-set-audio-row", view.msg(RdpKey::DialogFieldAudio), ct)
            .stacked(true)
            .control(audio_seg)
            .motion(motion),
        SettingRow::new("rdp-set-kb-row", view.msg(RdpKey::DialogFieldKeyboard), ct)
            .stacked(true)
            .control(kb_seg)
            .motion(motion),
    ]
}

fn render_rdp_display_defaults_group(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let mut group = SettingsGroup::new(ct).motion(motion);
    for row in build_rdp_display_rows(config, view, sink) {
        group = group.child(row);
    }
    group
}

fn render_rdp_profiles_list(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> AnyElement {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut profiles_col = div().w_full().flex().flex_col().gap(ui_rem(4.0));
    if config.profiles.is_empty() {
        profiles_col = profiles_col.child(
            Card::new(ct).padding(10.0).motion(motion).child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(view.msg(RdpKey::DialogNoSaved)),
            ),
        );
    } else {
        for (idx, profile) in config.profiles.iter().enumerate() {
            let p_row = profile.id.clone();
            let p_edit = profile.id.clone();
            let p_del = profile.id.clone();
            let r_sink = Rc::clone(sink);
            let e_sink = Rc::clone(sink);
            let d_sink = Rc::clone(sink);
            profiles_col = profiles_col.child(
                ListRow::new(
                    ("rdp-settings-profile-row", idx),
                    profile.display_name(),
                    ct,
                )
                .subtitle(profile.display_subtitle())
                .icon(IconName::Monitor.asset_path())
                .motion(motion)
                .on_click(move |w, cx| {
                    r_sink(
                        HostAction::plugin_message(
                            PLUGIN_ID,
                            RdpUiMsg::OpenEditModal(p_row.clone()),
                        ),
                        w,
                        cx,
                    );
                })
                .trailing(
                    div()
                        .flex()
                        .items_center()
                        .gap(ui_rem(4.0))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            Badge::new(view.msg(profile.security_protocol.message_key()), ct)
                                .tone(Tone::Neutral),
                        )
                        .child(
                            IconButton::new(("rdp-settings-profile-edit", idx), IconName::Edit, ct)
                                .variant(ButtonVariant::Ghost)
                                .box_size(22.0)
                                .icon_size(13.0)
                                .tooltip(view.msg(CoreKey::CommonEdit))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    cx.stop_propagation();
                                    e_sink(
                                        HostAction::plugin_message(
                                            PLUGIN_ID,
                                            RdpUiMsg::OpenEditModal(p_edit.clone()),
                                        ),
                                        w,
                                        cx,
                                    );
                                }),
                        )
                        .child(
                            IconButton::new(("rdp-settings-profile-del", idx), IconName::Trash, ct)
                                .variant(ButtonVariant::Ghost)
                                .danger_hover(true)
                                .box_size(22.0)
                                .icon_size(13.0)
                                .tooltip(view.msg(CoreKey::CommonDelete))
                                .motion(motion)
                                .on_click(move |w, cx| {
                                    cx.stop_propagation();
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
    profiles_col.into_any_element()
}

fn render_rdp_certs_section(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> (SectionHeader, AnyElement) {
    let theme = view.theme;
    let ct = &theme.components;
    let motion = view.effective_motion();

    let mut certs_col = div().w_full().flex().flex_col().gap(ui_rem(4.0));
    if config.known_hosts.is_empty() {
        certs_col = certs_col.child(
            Card::new(ct).padding(10.0).motion(motion).child(
                div()
                    .w_full()
                    .min_w(ui_rem(0.0))
                    .text_size(ui_rem(11.5))
                    .text_color(theme.text_muted)
                    .child(view.msg(RdpKey::SettingsNoTrustedCerts)),
            ),
        );
    } else {
        for (idx, kh) in config.known_hosts.iter().enumerate() {
            let ep = kh.endpoint.clone();
            let rev_sink = Rc::clone(sink);
            let fp_short = format_fingerprint_display(&kh.sha256_fingerprint);
            certs_col = certs_col.child(
                ListRow::new(("rdp-cert-row", idx), kh.endpoint.clone(), ct)
                    .subtitle(fp_short)
                    .icon(IconName::ShieldCheck.asset_path())
                    .motion(motion)
                    .trailing(
                        Button::new(
                            ("rdp-cert-revoke", idx),
                            view.msg(RdpKey::SettingsRevokeCert),
                            ct,
                        )
                        .variant(ButtonVariant::Ghost)
                        .size(ControlSize::Xs)
                        .motion(motion)
                        .on_click(move |w, cx| {
                            rev_sink(
                                HostAction::plugin_message(
                                    PLUGIN_ID,
                                    RdpUiMsg::RevokeKnownHost(ep.clone()),
                                ),
                                w,
                                cx,
                            );
                        }),
                    ),
            );
        }
    }

    let mut certs_header = SectionHeader::new(view.msg(RdpKey::SettingsSecTrustedCerts), ct);
    if !config.known_hosts.is_empty() {
        let clr_sink = Rc::clone(sink);
        certs_header = certs_header.trailing_element(
            Button::new("rdp-certs-clear", view.msg(RdpKey::SettingsClearCerts), ct)
                .variant(ButtonVariant::Ghost)
                .size(ControlSize::Xs)
                .motion(motion)
                .on_click(move |w, cx| {
                    clr_sink(
                        HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ClearAllKnownHosts),
                        w,
                        cx,
                    );
                }),
        );
    }

    (certs_header, certs_col.into_any_element())
}

fn render_rdp_experience_group(
    config: &RdpPluginConfig,
    view: &WorkspaceRenderView<'_>,
    sink: &HostActionSink,
) -> SettingsGroup {
    let ct = &view.theme.components;
    let motion = view.effective_motion();
    let cache_sink = Rc::clone(sink);
    let hid_sink = Rc::clone(sink);
    let font_sink = Rc::clone(sink);
    let wp_sink = Rc::clone(sink);
    let cmp_sink = Rc::clone(sink);

    SettingsGroup::new(ct)
        .motion(motion)
        .child(
            ToggleRow::new(
                "rdp-set-cache",
                view.msg(RdpKey::DialogToggleBitmapCache),
                config.default_bitmap_caching,
                ct,
            )
            .group_position(GroupRowPosition::First)
            .motion(motion)
            .on_toggle(move |w, cx| {
                cache_sink(
                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ToggleDefaultBitmapCaching),
                    w,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "rdp-set-suppress",
                view.msg(RdpKey::LiveSuppressHidden),
                config.default_suppress_output_when_hidden,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .motion(motion)
            .on_toggle(move |w, cx| {
                hid_sink(
                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ToggleDefaultSuppressHidden),
                    w,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "rdp-set-font",
                view.msg(RdpKey::DialogToggleFontSmoothing),
                config.default_experience.font_smoothing,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .motion(motion)
            .on_toggle(move |w, cx| {
                font_sink(
                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ToggleDefaultFontSmoothing),
                    w,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "rdp-set-wp",
                view.msg(RdpKey::DialogToggleWallpaper),
                config.default_experience.show_wallpaper,
                ct,
            )
            .group_position(GroupRowPosition::Middle)
            .motion(motion)
            .on_toggle(move |w, cx| {
                wp_sink(
                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ToggleDefaultWallpaper),
                    w,
                    cx,
                );
            }),
        )
        .child(
            ToggleRow::new(
                "rdp-set-comp-exp",
                view.msg(RdpKey::DialogToggleComposition),
                config.default_experience.desktop_composition,
                ct,
            )
            .group_position(GroupRowPosition::Last)
            .motion(motion)
            .on_toggle(move |w, cx| {
                cmp_sink(
                    HostAction::plugin_message(PLUGIN_ID, RdpUiMsg::ToggleDefaultComposition),
                    w,
                    cx,
                );
            }),
        )
}
